package com.flashmind.beep.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import com.flashmind.beep.components.DiffSheet
import com.flashmind.beep.components.HtmlPreviewSheet
import com.flashmind.beep.components.Model3dViewerSheet
import com.flashmind.beep.components.OpenUiRenderer
import com.flashmind.beep.components.PdfViewerSheet
import com.flashmind.beep.components.StatusIndicator
import com.flashmind.beep.components.TranscriptSegment
import com.flashmind.beep.components.splitTranscriptSegments
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.MobileChatEntry
import com.flashmind.beep.core.MobileChatEntryKind
import com.flashmind.beep.core.MobilePendingQuestion
import com.flashmind.beep.core.MobileQuestionOption
import com.flashmind.beep.core.MobileRowStatus
import com.flashmind.beep.core.MobileTodoItem
import com.flashmind.beep.core.MobileTodoStatus
import com.flashmind.beep.core.MobileToolStep
import com.flashmind.beep.core.MobileTranscriptLoad
import com.flashmind.beep.core.MobileWorktreeDiff
import com.flashmind.beep.core.SessionArtifact
import com.flashmind.beep.core.UiEvent
import com.flashmind.beep.theme.BeepMonoCode
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme
import com.mikepenz.markdown.m3.Markdown

/**
 * Calm Session conversation screen:
 * - Virtualized `LazyColumn` rendering 15sp Markdown prose, declarative OpenUI blocks,
 *   and quiet single-line tool rows.
 * - Collapsible single-line todo dock stacked cleanly above a floating #1F1F1F composer.
 * - Top-bar actions for Changes (`DiffSheet`) and Preview (`HtmlPreviewSheet`), plus
 *   inline artifact triggers for `PdfViewerSheet` and `Model3dViewerSheet`.
 */
@Composable
fun SessionChatScreen(
    uiState: BeepUiState,
    machineId: String,
    sessionId: String,
    onEvent: (UiEvent) -> Unit,
    onNavigateBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val haptics = LocalHapticFeedback.current
    val detail = uiState.openSession
    val diff = uiState.openDiff
    val listState = rememberLazyListState()

    var draftText by rememberSaveable(machineId, sessionId) { mutableStateOf("") }
    var showDiffSheet by remember { mutableStateOf(false) }
    var activeHtmlArtifact by remember { mutableStateOf<SessionArtifact.HtmlPreview?>(null) }
    var activePdfArtifact by remember { mutableStateOf<SessionArtifact.PdfDocument?>(null) }
    var activeModel3dArtifact by remember { mutableStateOf<SessionArtifact.Model3dAsset?>(null) }

    LaunchedEffect(machineId, sessionId) {
        val current = uiState.openSession?.row
        if (current == null || current.machineId != machineId || current.id != sessionId) {
            onEvent(UiEvent.SelectSession(machineId, sessionId))
        }
    }

    val entries = detail?.entries.orEmpty()
    val pendingQuestion = detail?.pendingQuestion
    val transcriptItemCount = entries.size + if (pendingQuestion != null) 1 else 0
    LaunchedEffect(entries.size, pendingQuestion?.id) {
        if (transcriptItemCount > 0) {
            listState.animateScrollToItem(transcriptItemCount - 1)
        }
    }

    val latestHtml = remember(entries, detail?.row?.title) {
        entries.asReversed()
            .flatMap { it.artifacts }
            .filterIsInstance<SessionArtifact.HtmlPreview>()
            .firstOrNull()
            ?: SessionArtifact.HtmlPreview(
                title = detail?.row?.title ?: "Session preview",
                path = "preview.html",
                htmlContent = buildFallbackPreviewHtml(
                    title = detail?.row?.title ?: "Session",
                    branch = detail?.row?.branch,
                ),
            )
    }

    fun answerPendingQuestion(questionId: String, answer: String) {
        val trimmed = answer.trim()
        if (trimmed.isEmpty()) return
        if (uiState.hapticsEnabled) {
            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        }
        onEvent(
            UiEvent.AnswerQuestion(
                questionId = questionId,
                answer = trimmed,
                machineId = machineId,
                sessionId = sessionId,
            ),
        )
    }

    fun sendMessage(text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        val activeQuestion = pendingQuestion?.takeIf { it.allowFreeText }
        if (activeQuestion != null) {
            answerPendingQuestion(activeQuestion.id, trimmed)
            return
        }
        if (uiState.hapticsEnabled) {
            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
        }
        onEvent(UiEvent.SendPrompt(machineId, sessionId, trimmed))
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.frame)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding(),
    ) {
        SessionTopBar(
            title = detail?.row?.title ?: sessionId,
            subtitle = buildSubtitle(
                project = detail?.row?.projectName,
                machine = detail?.row?.machineName ?: machineId,
                branch = detail?.row?.branch,
            ),
            status = detail?.row?.status ?: MobileRowStatus.IDLE,
            diff = diff,
            changedFiles = detail?.row?.changedFiles ?: 0,
            onBack = onNavigateBack,
            onOpenChanges = { showDiffSheet = true },
            onOpenPreview = { activeHtmlArtifact = latestHtml },
        )

        HorizontalDivider(color = colors.border, thickness = 1.dp)

        val loadState = detail?.load ?: MobileTranscriptLoad.Loading
        when {
            loadState is MobileTranscriptLoad.Failed -> {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f)
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = loadState.reason,
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.err,
                    )
                }
            }

            (loadState == MobileTranscriptLoad.Loading || loadState == MobileTranscriptLoad.Idle) &&
                entries.isEmpty() &&
                pendingQuestion == null -> {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "Loading transcript...",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.muted,
                    )
                }
            }

            else -> {
                LazyColumn(
                    state = listState,
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(18.dp),
                ) {
                    items(entries, key = { it.id }) { entry ->
                        ChatEntryBlock(
                            entry = entry,
                            onOpenUiAction = { prompt -> sendMessage(prompt) },
                            onOpenArtifact = { artifact ->
                                when (artifact) {
                                    is SessionArtifact.HtmlPreview -> activeHtmlArtifact = artifact
                                    is SessionArtifact.PdfDocument -> activePdfArtifact = artifact
                                    is SessionArtifact.Model3dAsset -> activeModel3dArtifact = artifact
                                }
                            },
                        )
                    }

                    if (pendingQuestion != null) {
                        item(key = "pending-question-${pendingQuestion.id}") {
                            CalmApprovalCard(
                                question = pendingQuestion,
                                onSelectOption = { option ->
                                    val answer = option.id.trim().ifEmpty { option.label.trim() }
                                    answerPendingQuestion(pendingQuestion.id, answer)
                                },
                            )
                        }
                    }
                }
            }
        }

        val todos = detail?.todos.orEmpty()
        if (todos.isNotEmpty()) {
            CollapsibleTodoDock(
                todos = todos,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            )
        }

        FloatingSessionComposer(
            draft = draftText,
            onDraftChange = { draftText = it },
            agentLabel = detail?.row?.model ?: detail?.row?.agent ?: "claude",
            canReply = detail?.canReply ?: true,
            placeholder = when {
                !(detail?.canReply ?: true) -> "Session is read-only"
                pendingQuestion?.allowFreeText == true -> "Answer question or type custom instructions..."
                else -> "Reply to session..."
            },
            onSend = {
                val outgoing = draftText
                draftText = ""
                sendMessage(outgoing)
            },
        )
    }

    if (showDiffSheet) {
        DiffSheet(
            diff = diff,
            onDismiss = { showDiffSheet = false },
        )
    }

    activeHtmlArtifact?.let { html ->
        HtmlPreviewSheet(
            title = html.title,
            htmlContent = html.htmlContent,
            pathLabel = html.path,
            onDismiss = { activeHtmlArtifact = null },
        )
    }

    activePdfArtifact?.let { pdf ->
        PdfViewerSheet(
            title = pdf.title,
            filePath = pdf.path,
            onDismiss = { activePdfArtifact = null },
        )
    }

    activeModel3dArtifact?.let { asset ->
        Model3dViewerSheet(
            title = asset.title,
            assetPath = asset.path,
            format = asset.format,
            onDismiss = { activeModel3dArtifact = null },
        )
    }
}

@Composable
private fun SessionTopBar(
    title: String,
    subtitle: String,
    status: MobileRowStatus,
    diff: MobileWorktreeDiff?,
    changedFiles: Int,
    onBack: () -> Unit,
    onOpenChanges: () -> Unit,
    onOpenPreview: () -> Unit,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 10.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(RoundedCornerShape(BeepRadii.Md))
                .clickable(onClick = onBack),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Outlined.ArrowBack,
                contentDescription = "Back",
                tint = colors.fg,
                modifier = Modifier.size(20.dp),
            )
        }

        Spacer(modifier = Modifier.width(4.dp))
        StatusIndicator(status = status)
        Spacer(modifier = Modifier.width(8.dp))

        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                style = BeepMonoSmall,
                color = colors.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }

        Spacer(modifier = Modifier.width(8.dp))

        val chipShape = RoundedCornerShape(BeepRadii.Md)
        Row(
            modifier = Modifier
                .height(32.dp)
                .clip(chipShape)
                .background(colors.elevated)
                .border(1.dp, colors.border, chipShape)
                .clickable(onClick = onOpenChanges)
                .padding(horizontal = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (diff != null && (diff.totalAdditions > 0 || diff.totalDeletions > 0)) {
                Text(
                    text = "+${diff.totalAdditions}",
                    style = BeepMonoSmall,
                    color = colors.ok,
                )
                Text(
                    text = "-${diff.totalDeletions}",
                    style = BeepMonoSmall,
                    color = colors.err,
                )
            } else {
                Text(
                    text = if (changedFiles > 0) "Changes $changedFiles" else "Changes",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.fg,
                )
            }
        }

        Spacer(modifier = Modifier.width(6.dp))

        Box(
            modifier = Modifier
                .height(32.dp)
                .clip(chipShape)
                .background(colors.elevated)
                .border(1.dp, colors.border, chipShape)
                .clickable(onClick = onOpenPreview)
                .padding(horizontal = 10.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = "Preview",
                style = MaterialTheme.typography.labelMedium,
                color = colors.fg,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatEntryBlock(
    entry: MobileChatEntry,
    onOpenUiAction: (String) -> Unit,
    onOpenArtifact: (SessionArtifact) -> Unit,
) {
    val colors = BeepTheme.colors
    when (val kind = entry.kind) {
        MobileChatEntryKind.User -> {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                Column(
                    modifier = Modifier
                        .widthIn(max = 310.dp)
                        .clip(RoundedCornerShape(BeepRadii.Lg))
                        .background(colors.elevated)
                        .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = entry.markdown,
                        style = MaterialTheme.typography.bodyLarge,
                        color = colors.fg,
                    )
                    if (!entry.timestampLabel.isNullOrBlank()) {
                        Text(
                            text = entry.timestampLabel,
                            style = BeepMonoSmall,
                            color = colors.dim,
                        )
                    }
                }
            }
        }

        is MobileChatEntryKind.Assistant -> {
            val segments = remember(entry.markdown) { splitTranscriptSegments(entry.markdown) }
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (kind.tools.isNotEmpty()) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        kind.tools.forEach { step ->
                            QuietToolStepRow(step = step)
                        }
                    }
                }

                segments.forEach { segment ->
                    when (segment) {
                        is TranscriptSegment.Prose -> {
                            Markdown(
                                content = segment.markdown,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        is TranscriptSegment.OpenUiBlock -> {
                            OpenUiRenderer(
                                source = segment.source,
                                onAction = onOpenUiAction,
                            )
                        }
                    }
                }

                if (entry.artifacts.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        entry.artifacts.forEach { artifact ->
                            val tag = when (artifact) {
                                is SessionArtifact.HtmlPreview -> "HTML"
                                is SessionArtifact.PdfDocument -> "PDF"
                                is SessionArtifact.Model3dAsset -> "3D"
                            }
                            val shape = RoundedCornerShape(BeepRadii.Md)
                            Row(
                                modifier = Modifier
                                    .heightIn(min = 32.dp)
                                    .clip(shape)
                                    .background(colors.sheet)
                                    .border(1.dp, colors.border, shape)
                                    .clickable { onOpenArtifact(artifact) }
                                    .padding(horizontal = 10.dp, vertical = 6.dp),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = tag,
                                    style = BeepMonoSmall,
                                    color = colors.muted,
                                )
                                Text(
                                    text = artifact.title,
                                    style = BeepMonoSmall,
                                    color = colors.fg,
                                )
                            }
                        }
                    }
                }
            }
        }

        MobileChatEntryKind.SystemNote -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(BeepRadii.Md))
                    .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = entry.markdown,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.muted,
                    modifier = Modifier.weight(1f),
                )
                if (!entry.timestampLabel.isNullOrBlank()) {
                    Spacer(modifier = Modifier.width(8.dp))
                    Text(
                        text = entry.timestampLabel,
                        style = BeepMonoSmall,
                        color = colors.dim,
                    )
                }
            }
        }

        MobileChatEntryKind.Error -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(IntrinsicSize.Min)
                    .clip(RoundedCornerShape(BeepRadii.Md))
                    .background(colors.sheet)
                    .border(1.dp, colors.err.copy(alpha = 0.4f), RoundedCornerShape(BeepRadii.Md)),
            ) {
                Box(
                    modifier = Modifier
                        .width(3.dp)
                        .fillMaxHeight()
                        .background(colors.err),
                )
                Text(
                    text = entry.markdown,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.err,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                )
            }
        }
    }
}

@Composable
private fun QuietToolStepRow(step: MobileToolStep) {
    val colors = BeepTheme.colors
    var expanded by remember { mutableStateOf(false) }
    val status = MobileRowStatus.fromFacts(
        working = step.running,
        failed = step.failed,
    )

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(BeepRadii.Sm))
            .clickable(enabled = !step.detail.isNullOrBlank()) { expanded = !expanded }
            .padding(vertical = 3.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (status == MobileRowStatus.IDLE) {
                Box(
                    modifier = Modifier.size(14.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .size(4.dp)
                            .clip(CircleShape)
                            .background(colors.dim),
                    )
                }
            } else {
                StatusIndicator(status = status)
            }
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = step.label,
                style = BeepMonoSmall,
                color = if (step.failed) colors.err else colors.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (!step.detail.isNullOrBlank() && !expanded) {
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = step.detail,
                    style = BeepMonoSmall,
                    color = colors.dim,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        AnimatedVisibility(visible = expanded && !step.detail.isNullOrBlank()) {
            Text(
                text = step.detail.orEmpty(),
                style = BeepMonoSmall,
                color = colors.dim,
                modifier = Modifier.padding(start = 22.dp, top = 4.dp),
            )
        }
    }
}

@Composable
private fun CollapsibleTodoDock(
    todos: List<MobileTodoItem>,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    var expanded by rememberSaveable { mutableStateOf(false) }
    val completedCount = todos.count { it.status == MobileTodoStatus.COMPLETED }
    val activeTodo = todos.firstOrNull { it.status == MobileTodoStatus.IN_PROGRESS }
        ?: todos.firstOrNull { it.status == MobileTodoStatus.PENDING }
        ?: todos.last()
    val shape = RoundedCornerShape(BeepRadii.Md)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(colors.sheet)
            .border(1.dp, colors.border, shape)
            .clickable { expanded = !expanded }
            .padding(horizontal = 12.dp, vertical = 9.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusIndicator(
                status = if (completedCount == todos.size) {
                    MobileRowStatus.UNREAD
                } else {
                    MobileRowStatus.WORKING
                },
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = "$completedCount/${todos.size}",
                style = BeepMonoSmall,
                color = colors.muted,
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = activeTodo.text,
                style = MaterialTheme.typography.bodySmall,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = if (expanded) "Hide" else "Tasks",
                style = MaterialTheme.typography.labelMedium,
                color = colors.dim,
            )
        }

        AnimatedVisibility(visible = expanded) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                HorizontalDivider(color = colors.border, thickness = 1.dp)
                todos.forEach { item ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val dotColor = when (item.status) {
                            MobileTodoStatus.COMPLETED -> colors.ok
                            MobileTodoStatus.IN_PROGRESS -> colors.needsYou
                            MobileTodoStatus.PENDING -> colors.dim
                        }
                        Box(
                            modifier = Modifier.size(14.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(6.dp)
                                    .clip(CircleShape)
                                    .background(dotColor),
                            )
                        }
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = item.text,
                            style = MaterialTheme.typography.bodySmall,
                            color = if (item.status == MobileTodoStatus.COMPLETED) {
                                colors.muted
                            } else {
                                colors.fg
                            },
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun CalmApprovalCard(
    question: MobilePendingQuestion,
    onSelectOption: (MobileQuestionOption) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val cardShape = RoundedCornerShape(BeepRadii.Md)
    val titleText = question.text.trim().ifEmpty { "Approval needed" }
    val commandDetail = question.detail?.trim()?.takeIf { it.isNotEmpty() }
    val primaryIndex = remember(question.options) {
        question.options.indexOfFirst { opt ->
            val normalized = opt.id.trim().lowercase()
            normalized.startsWith("allow") || normalized.startsWith("approve")
        }.takeIf { it >= 0 } ?: 0
    }
    val useStackedOptions = remember(question.options) {
        question.options.size > 4 ||
            question.options.any { !it.description.isNullOrBlank() || it.label.trim().length > 28 } ||
            question.options.sumOf { it.label.trim().length } > 64
    }

    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .clip(cardShape)
            .background(colors.elevated)
            .border(1.dp, colors.border, cardShape),
    ) {
        Box(
            modifier = Modifier
                .width(3.dp)
                .fillMaxHeight()
                .background(colors.needsYou),
        )

        Column(
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Box(modifier = Modifier.padding(top = 3.dp)) {
                    StatusIndicator(status = MobileRowStatus.NEEDS_YOU)
                }
                Text(
                    text = titleText,
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.fg,
                    modifier = Modifier.weight(1f),
                )
            }

            if (commandDetail != null) {
                val cmdShape = RoundedCornerShape(BeepRadii.Sm)
                val scrollState = rememberScrollState()
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(cmdShape)
                        .background(colors.frame)
                        .border(1.dp, colors.border, cmdShape)
                        .horizontalScroll(scrollState)
                        .padding(horizontal = 10.dp, vertical = 7.dp),
                ) {
                    Text(
                        text = commandDetail,
                        style = BeepMonoCode,
                        color = colors.fg,
                    )
                }
            }

            if (question.options.isNotEmpty()) {
                if (useStackedOptions) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        question.options.forEachIndexed { index, option ->
                            val isPrimary = index == primaryIndex
                            val btnShape = RoundedCornerShape(BeepRadii.Sm)
                            val label = option.label.trim().ifEmpty { option.id.trim() }
                            val desc = option.description?.trim()?.takeIf { it.isNotEmpty() }

                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(btnShape)
                                    .background(if (isPrimary) colors.primaryFill else colors.sheet)
                                    .border(
                                        1.dp,
                                        if (isPrimary) colors.primaryFill else colors.border,
                                        btnShape,
                                    )
                                    .clickable { onSelectOption(option) }
                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text(
                                    text = label,
                                    style = MaterialTheme.typography.labelLarge,
                                    color = if (isPrimary) colors.primaryOnFill else colors.fg,
                                )
                                if (desc != null) {
                                    Text(
                                        text = desc,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = if (isPrimary) {
                                            colors.primaryOnFill.copy(alpha = 0.78f)
                                        } else {
                                            colors.muted
                                        },
                                    )
                                }
                            }
                        }
                    }
                } else {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        question.options.forEachIndexed { index, option ->
                            val isPrimary = index == primaryIndex
                            val btnShape = RoundedCornerShape(BeepRadii.Sm)
                            val label = option.label.trim().ifEmpty { option.id.trim() }

                            Box(
                                modifier = Modifier
                                    .heightIn(min = 32.dp)
                                    .clip(btnShape)
                                    .background(if (isPrimary) colors.primaryFill else colors.sheet)
                                    .border(
                                        1.dp,
                                        if (isPrimary) colors.primaryFill else colors.border,
                                        btnShape,
                                    )
                                    .clickable { onSelectOption(option) }
                                    .padding(horizontal = 12.dp, vertical = 6.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = label,
                                    style = MaterialTheme.typography.labelLarge,
                                    color = if (isPrimary) colors.primaryOnFill else colors.fg,
                                )
                            }
                        }
                    }
                }
            }

            if (question.allowFreeText) {
                Text(
                    text = if (question.options.isEmpty()) {
                        "Type a reply in the composer below."
                    } else {
                        "Or type a custom reply in the composer below."
                    },
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.muted,
                )
            }
        }
    }
}

@Composable
private fun FloatingSessionComposer(
    draft: String,
    onDraftChange: (String) -> Unit,
    agentLabel: String,
    canReply: Boolean,
    placeholder: String = if (canReply) "Reply to session..." else "Session is read-only",
    onSend: () -> Unit,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Lg)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .clip(shape)
            .background(colors.elevated)
            .border(1.dp, colors.borderStrong, shape)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            if (draft.isEmpty()) {
                Text(
                    text = placeholder,
                    style = MaterialTheme.typography.bodyLarge,
                    color = colors.dim,
                )
            }
            BasicTextField(
                value = draft,
                onValueChange = onDraftChange,
                enabled = canReply,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.fg),
                cursorBrush = SolidColor(colors.fg),
                maxLines = 5,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = agentLabel,
                style = BeepMonoSmall,
                color = colors.muted,
            )

            val enabled = canReply && draft.isNotBlank()
            val btnShape = RoundedCornerShape(BeepRadii.Md)
            Box(
                modifier = Modifier
                    .height(32.dp)
                    .clip(btnShape)
                    .background(if (enabled) colors.primaryFill else colors.activePill)
                    .clickable(enabled = enabled, onClick = onSend)
                    .padding(horizontal = 14.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "Send",
                    style = MaterialTheme.typography.labelLarge,
                    color = if (enabled) colors.primaryOnFill else colors.dim,
                )
            }
        }
    }
}

private fun buildSubtitle(
    project: String?,
    machine: String,
    branch: String?,
): String = buildList {
    if (!project.isNullOrBlank()) add(project)
    add(machine)
    if (!branch.isNullOrBlank()) add(branch)
}.joinToString(" / ")

private fun buildFallbackPreviewHtml(title: String, branch: String?): String = """
    <!doctype html>
    <html>
    <head>
      <meta charset="utf-8" />
      <meta name="viewport" content="width=device-width, initial-scale=1" />
      <style>
        body {
          margin: 0;
          padding: 20px;
          background: #111111;
          color: #E7E7E7;
          font-family: -apple-system, sans-serif;
        }
        .box {
          border: 1px solid #262626;
          border-radius: 12px;
          padding: 16px;
          background: #171717;
        }
        .sub { color: #8E8E93; font-family: monospace; font-size: 12px; margin-top: 6px; }
      </style>
    </head>
    <body>
      <div class="box">
        <div>$title</div>
        <div class="sub">Branch: ${branch ?: "main"}</div>
      </div>
    </body>
    </html>
""".trimIndent()
