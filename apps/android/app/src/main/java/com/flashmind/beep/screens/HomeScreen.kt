package com.flashmind.beep.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.flashmind.beep.components.ProjectFace
import com.flashmind.beep.components.StatusIndicator
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.MobileMeshBanner
import com.flashmind.beep.core.MobileSessionRow
import com.flashmind.beep.core.UiEvent
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme

/**
 * Calm Home B layout (`docs/calm-ui/plan.md`):
 * - Open hairline cards for sessions that need user input, with quick-reply choices and "Later" snooze.
 * - Working and Unread Finished single-line hairline lists.
 * - Floating #1F1F1F composer anchored at the bottom to start a new session.
 */
@Composable
fun HomeScreen(
    uiState: BeepUiState,
    onEvent: (UiEvent) -> Unit,
    onOpenSession: (machineId: String, sessionId: String) -> Unit,
    onOpenQrPairing: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val haptics = LocalHapticFeedback.current
    var composerPrompt by rememberSaveable { mutableStateOf("") }

    fun triggerHaptic(strong: Boolean = false) {
        if (uiState.hapticsEnabled) {
            haptics.performHapticFeedback(
                if (strong) HapticFeedbackType.LongPress else HapticFeedbackType.TextHandleMove,
            )
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.frame)
            .imePadding(),
    ) {
        HomeTopHeader(
            banner = uiState.banner,
            onPairClick = onOpenQrPairing,
        )

        val alertText = uiState.errorMessage ?: uiState.noticeMessage
        if (!alertText.isNullOrBlank()) {
            val isError = uiState.errorMessage != null
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 6.dp)
                    .clip(RoundedCornerShape(BeepRadii.Md))
                    .background(colors.sheet)
                    .border(
                        1.dp,
                        if (isError) colors.err.copy(alpha = 0.45f) else colors.border,
                        RoundedCornerShape(BeepRadii.Md),
                    )
                    .clickable { onEvent(UiEvent.DismissNotice) }
                    .padding(horizontal = 12.dp, vertical = 9.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = alertText,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (isError) colors.err else colors.fg,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "Dismiss",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.muted,
                )
            }
        }

        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            val needsYou = uiState.needsYouSessions
            if (needsYou.isNotEmpty()) {
                item(key = "header-needs-you") {
                    CalmSectionHeader(title = "Needs you", count = needsYou.size)
                }
                items(
                    count = needsYou.size,
                    key = { idx -> "needs-${needsYou[idx].machineId}-${needsYou[idx].id}" },
                ) { idx ->
                    val row = needsYou[idx]
                    NeedsYouCard(
                        row = row,
                        onOpen = {
                            triggerHaptic()
                            onEvent(UiEvent.SelectSession(row.machineId, row.id))
                            onOpenSession(row.machineId, row.id)
                        },
                        onQuickReply = { choice ->
                            triggerHaptic(strong = true)
                            onEvent(UiEvent.SendPrompt(row.machineId, row.id, choice))
                        },
                        onSnooze = {
                            triggerHaptic()
                            onEvent(UiEvent.SnoozeSession(row))
                        },
                    )
                }
            }

            val working = uiState.workingSessions
            if (working.isNotEmpty()) {
                item(key = "section-working") {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        CalmSectionHeader(title = "Working", count = working.size)
                        CalmSessionListCard(
                            rows = working,
                            onRowClick = { row ->
                                triggerHaptic()
                                onEvent(UiEvent.SelectSession(row.machineId, row.id))
                                onOpenSession(row.machineId, row.id)
                            },
                        )
                    }
                }
            }

            val finished = uiState.unreadFinishedSessions
            if (finished.isNotEmpty()) {
                item(key = "section-finished") {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        CalmSectionHeader(title = "Finished", count = finished.size)
                        CalmSessionListCard(
                            rows = finished,
                            onRowClick = { row ->
                                triggerHaptic()
                                onEvent(UiEvent.SelectSession(row.machineId, row.id))
                                onOpenSession(row.machineId, row.id)
                            },
                        )
                    }
                }
            }

            if (needsYou.isEmpty() && working.isEmpty() && finished.isEmpty()) {
                item(key = "calm-empty") {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(BeepRadii.Lg))
                            .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                            .padding(20.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = "All quiet across your machines",
                            style = MaterialTheme.typography.titleMedium,
                            color = colors.fg,
                        )
                        Text(
                            text = "Start a session below or browse recent work in Projects.",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.muted,
                        )
                    }
                }
            }
        }

        HomeNewSessionComposer(
            uiState = uiState,
            prompt = composerPrompt,
            onPromptChange = { composerPrompt = it },
            onSelectProject = { onEvent(UiEvent.SelectProject(it)) },
            onSelectMachine = { onEvent(UiEvent.SelectTargetMachine(it)) },
            onSelectModel = { onEvent(UiEvent.SelectModel(it)) },
            onSubmit = {
                val trimmed = composerPrompt.trim()
                if (trimmed.isNotEmpty()) {
                    triggerHaptic(strong = true)
                    composerPrompt = ""
                    onEvent(
                        UiEvent.StartSession(
                            prompt = trimmed,
                            onStarted = { machineId, sessionId ->
                                onOpenSession(machineId, sessionId)
                            },
                        ),
                    )
                }
            },
        )
    }
}

@Composable
private fun HomeTopHeader(
    banner: MobileMeshBanner,
    onPairClick: () -> Unit,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 14.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = "Beep",
                style = MaterialTheme.typography.headlineSmall,
                color = colors.fg,
            )
            val statusLine = when (banner) {
                MobileMeshBanner.Opening -> "Connecting to mesh..."
                is MobileMeshBanner.Ready -> "${banner.onlineMachines} machines online"
                MobileMeshBanner.Unpaired -> "Not paired with a desktop"
                is MobileMeshBanner.Failed -> "Mesh error: ${banner.reason}"
            }
            Text(
                text = statusLine,
                style = MaterialTheme.typography.bodySmall,
                color = if (banner is MobileMeshBanner.Failed) colors.err else colors.muted,
            )
        }

        if (banner is MobileMeshBanner.Unpaired || banner is MobileMeshBanner.Failed) {
            Box(
                modifier = Modifier
                    .heightIn(min = 32.dp)
                    .clip(RoundedCornerShape(BeepRadii.Md))
                    .background(colors.primaryFill)
                    .clickable(onClick = onPairClick)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "Pair QR",
                    style = MaterialTheme.typography.labelLarge,
                    color = colors.primaryOnFill,
                )
            }
        }
    }
}

@Composable
fun CalmSectionHeader(
    title: String,
    count: Int? = null,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmall,
            color = colors.muted,
        )
        if (count != null) {
            Text(
                text = count.toString(),
                style = BeepMonoSmall,
                color = colors.dim,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun NeedsYouCard(
    row: MobileSessionRow,
    onOpen: () -> Unit,
    onQuickReply: (String) -> Unit,
    onSnooze: () -> Unit,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Lg)
    val options = if (row.quickOptions.isNotEmpty()) {
        row.quickOptions
    } else {
        listOf("Approve", "Continue")
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .border(1.dp, colors.border, shape)
            .clickable(onClick = onOpen)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusIndicator(status = row.status)
            Spacer(modifier = Modifier.width(10.dp))
            Text(
                text = row.title,
                style = MaterialTheme.typography.bodyLarge,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Spacer(modifier = Modifier.width(8.dp))
            if (!row.projectName.isNullOrBlank()) {
                ProjectFace(projectName = row.projectName, size = 20.dp)
                Spacer(modifier = Modifier.width(8.dp))
            }
            Text(
                text = row.updatedLabel,
                style = BeepMonoSmall,
                color = colors.dim,
            )
        }

        val promptDetail = row.questionText ?: row.doing
        if (!promptDetail.isNullOrBlank()) {
            Text(
                text = promptDetail,
                style = MaterialTheme.typography.bodyMedium,
                color = colors.muted,
                modifier = Modifier.padding(start = 24.dp),
            )
        }

        FlowRow(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 24.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            options.forEachIndexed { index, option ->
                val isPrimary = index == 0
                val btnShape = RoundedCornerShape(BeepRadii.Md)
                Box(
                    modifier = Modifier
                        .heightIn(min = 32.dp)
                        .clip(btnShape)
                        .background(if (isPrimary) colors.primaryFill else colors.elevated)
                        .border(
                            1.dp,
                            if (isPrimary) colors.primaryFill else colors.border,
                            btnShape,
                        )
                        .clickable { onQuickReply(option) }
                        .padding(horizontal = 12.dp, vertical = 6.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = option,
                        style = MaterialTheme.typography.labelLarge,
                        color = if (isPrimary) colors.primaryOnFill else colors.fg,
                    )
                }
            }

            val laterShape = RoundedCornerShape(BeepRadii.Md)
            Box(
                modifier = Modifier
                    .heightIn(min = 32.dp)
                    .clip(laterShape)
                    .border(1.dp, colors.border, laterShape)
                    .clickable(onClick = onSnooze)
                    .padding(horizontal = 11.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "Later",
                    style = MaterialTheme.typography.labelLarge,
                    color = colors.muted,
                )
            }
        }
    }
}

@Composable
fun CalmSessionListCard(
    rows: List<MobileSessionRow>,
    onRowClick: (MobileSessionRow) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Lg)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .border(1.dp, colors.border, shape),
    ) {
        rows.forEachIndexed { index, row ->
            if (index > 0) {
                HorizontalDivider(color = colors.border, thickness = 1.dp)
            }
            CalmSessionRow(
                row = row,
                onClick = { onRowClick(row) },
            )
        }
    }
}

@Composable
fun CalmSessionRow(
    row: MobileSessionRow,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val secondary = buildString {
        if (!row.doing.isNullOrBlank()) {
            append(row.doing)
        } else {
            append(row.projectName ?: row.machineName)
            append(" on ")
            append(row.machineName)
        }
    }

    Row(
        modifier = modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusIndicator(status = row.status)
        Spacer(modifier = Modifier.width(10.dp))
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = row.title,
                style = MaterialTheme.typography.bodyLarge,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = secondary,
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(modifier = Modifier.width(10.dp))
        if (!row.projectName.isNullOrBlank()) {
            ProjectFace(projectName = row.projectName, size = 20.dp)
            Spacer(modifier = Modifier.width(8.dp))
        }
        Text(
            text = row.updatedLabel,
            style = BeepMonoSmall,
            color = colors.dim,
        )
    }
}

@Composable
private fun HomeNewSessionComposer(
    uiState: BeepUiState,
    prompt: String,
    onPromptChange: (String) -> Unit,
    onSelectProject: (String?) -> Unit,
    onSelectMachine: (String) -> Unit,
    onSelectModel: (com.flashmind.beep.core.MobileModelChoice) -> Unit,
    onSubmit: () -> Unit,
) {
    val colors = BeepTheme.colors
    var showProjectMenu by remember { mutableStateOf(false) }
    var showMachineMenu by remember { mutableStateOf(false) }
    var showModelMenu by remember { mutableStateOf(false) }

    val activeProject = uiState.projects.find { it.id == uiState.selectedProjectId }
    val activeMachine = uiState.machines.find { it.id == uiState.selectedMachineId }
        ?: uiState.onlineMachines.firstOrNull()
    val activeModel = uiState.selectedModel ?: uiState.models.firstOrNull()

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .clip(RoundedCornerShape(BeepRadii.Lg))
            .background(colors.elevated)
            .border(1.dp, colors.borderStrong, RoundedCornerShape(BeepRadii.Lg))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            if (prompt.isEmpty()) {
                Text(
                    text = "Ask an agent or start a task...",
                    style = MaterialTheme.typography.bodyLarge,
                    color = colors.dim,
                )
            }
            BasicTextField(
                value = prompt,
                onValueChange = onPromptChange,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.fg),
                cursorBrush = SolidColor(colors.fg),
                maxLines = 4,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box {
                    ComposerPickerChip(
                        label = activeProject?.name?.substringAfterLast('/') ?: "Project",
                        onClick = { showProjectMenu = true },
                    )
                    DropdownMenu(
                        expanded = showProjectMenu,
                        onDismissRequest = { showProjectMenu = false },
                        containerColor = colors.elevated,
                    ) {
                        uiState.projects.forEach { proj ->
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = proj.name,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = colors.fg,
                                    )
                                },
                                onClick = {
                                    onSelectProject(proj.id)
                                    showProjectMenu = false
                                },
                            )
                        }
                    }
                }

                Box {
                    ComposerPickerChip(
                        label = activeMachine?.name ?: "Machine",
                        onClick = { showMachineMenu = true },
                    )
                    DropdownMenu(
                        expanded = showMachineMenu,
                        onDismissRequest = { showMachineMenu = false },
                        containerColor = colors.elevated,
                    ) {
                        uiState.machines.forEach { machine ->
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = if (machine.online) machine.name else "${machine.name} (offline)",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = if (machine.online) colors.fg else colors.dim,
                                    )
                                },
                                onClick = {
                                    if (machine.online) {
                                        onSelectMachine(machine.id)
                                    }
                                    showMachineMenu = false
                                },
                            )
                        }
                    }
                }

                Box {
                    ComposerPickerChip(
                        label = activeModel?.label ?: "Model",
                        onClick = { showModelMenu = true },
                    )
                    DropdownMenu(
                        expanded = showModelMenu,
                        onDismissRequest = { showModelMenu = false },
                        containerColor = colors.elevated,
                    ) {
                        uiState.models.forEach { choice ->
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = choice.label,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = colors.fg,
                                    )
                                },
                                onClick = {
                                    onSelectModel(choice)
                                    showModelMenu = false
                                },
                            )
                        }
                    }
                }
            }

            val canSend = prompt.isNotBlank()
            val sendShape = RoundedCornerShape(BeepRadii.Md)
            Box(
                modifier = Modifier
                    .height(32.dp)
                    .clip(sendShape)
                    .background(if (canSend) colors.primaryFill else colors.activePill)
                    .clickable(enabled = canSend, onClick = onSubmit)
                    .padding(horizontal = 14.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "Start",
                    style = MaterialTheme.typography.labelLarge,
                    color = if (canSend) colors.primaryOnFill else colors.dim,
                )
            }
        }
    }
}

@Composable
private fun ComposerPickerChip(
    label: String,
    onClick: () -> Unit,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Sm)
    Box(
        modifier = Modifier
            .clip(shape)
            .background(colors.sheet)
            .border(1.dp, colors.border, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 4.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = colors.muted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
