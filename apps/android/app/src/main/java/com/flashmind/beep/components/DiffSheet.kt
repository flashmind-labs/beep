package com.flashmind.beep.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.flashmind.beep.core.MobileDiffFile
import com.flashmind.beep.core.MobileDiffLine
import com.flashmind.beep.core.MobileDiffLineKind
import com.flashmind.beep.core.MobileWorktreeDiff
import com.flashmind.beep.theme.BeepMonoCode
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DiffSheet(
    diff: MobileWorktreeDiff?,
    onDismiss: () -> Unit,
) {
    val colors = BeepTheme.colors
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.sheet,
        contentColor = colors.fg,
        tonalElevation = 0.dp,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight(0.90f),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Changes",
                        style = MaterialTheme.typography.titleMedium,
                        color = colors.fg,
                    )
                    if (diff != null) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (!diff.branch.isNullOrBlank()) {
                                Text(
                                    text = diff.branch,
                                    style = BeepMonoSmall,
                                    color = colors.muted,
                                )
                            }
                            Text(
                                text = "${diff.files.size} files",
                                style = BeepMonoSmall,
                                color = colors.muted,
                            )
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
                        }
                    }
                }

                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(BeepRadii.Md))
                        .background(colors.elevated)
                        .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md))
                        .clickable(onClick = onDismiss)
                        .padding(horizontal = 12.dp, vertical = 6.dp),
                ) {
                    Text(
                        text = "Done",
                        style = MaterialTheme.typography.labelLarge,
                        color = colors.fg,
                    )
                }
            }

            HorizontalDivider(color = colors.border, thickness = 1.dp)

            if (diff == null || diff.files.isEmpty()) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(32.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "Working tree is clean.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.muted,
                    )
                }
            } else {
                if (diff.files.size > 1) {
                    LazyRow(
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        itemsIndexed(diff.files, key = { _, f -> f.path }) { index, file ->
                            val shortName = file.path.substringAfterLast('/')
                            Row(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(BeepRadii.Sm))
                                    .background(colors.elevated)
                                    .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Sm))
                                    .clickable {
                                        scope.launch { listState.animateScrollToItem(index) }
                                    }
                                    .padding(horizontal = 10.dp, vertical = 5.dp),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = shortName,
                                    style = BeepMonoSmall,
                                    color = colors.fg,
                                )
                                Text(
                                    text = "+${file.additions} -${file.deletions}",
                                    style = BeepMonoSmall,
                                    color = colors.muted,
                                )
                            }
                        }
                    }
                }

                LazyColumn(
                    state = listState,
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    itemsIndexed(diff.files, key = { _, file -> file.path }) { _, file ->
                        DiffFileCard(file = file)
                    }
                }
            }
        }
    }
}

@Composable
fun DiffFileCard(
    file: MobileDiffFile,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val codeScroll = rememberScrollState()

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(BeepRadii.Lg))
            .background(colors.frame)
            .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg)),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.elevated)
                .padding(horizontal = 12.dp, vertical = 9.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = file.path,
                style = BeepMonoSmall,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Spacer(modifier = Modifier.width(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "+${file.additions}",
                    style = BeepMonoSmall,
                    color = colors.ok,
                )
                Text(
                    text = "-${file.deletions}",
                    style = BeepMonoSmall,
                    color = colors.err,
                )
            }
        }

        HorizontalDivider(color = colors.border, thickness = 1.dp)

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(codeScroll),
        ) {
            file.lines.forEach { line ->
                DiffLineRow(line = line)
            }
        }
    }
}

@Composable
private fun DiffLineRow(line: MobileDiffLine) {
    val colors = BeepTheme.colors
    val rowBg = when (line.kind) {
        MobileDiffLineKind.ADDED -> colors.diffAddBg
        MobileDiffLineKind.REMOVED -> colors.diffDelBg
        MobileDiffLineKind.HUNK_HEADER -> colors.elevated.copy(alpha = 0.65f)
        MobileDiffLineKind.CONTEXT -> Color.Transparent
    }
    val textColor = when (line.kind) {
        MobileDiffLineKind.ADDED -> colors.fg
        MobileDiffLineKind.REMOVED -> colors.fg
        MobileDiffLineKind.HUNK_HEADER -> colors.muted
        MobileDiffLineKind.CONTEXT -> colors.fg.copy(alpha = 0.88f)
    }
    val prefix = when (line.kind) {
        MobileDiffLineKind.ADDED -> "+"
        MobileDiffLineKind.REMOVED -> "-"
        MobileDiffLineKind.HUNK_HEADER -> ""
        MobileDiffLineKind.CONTEXT -> " "
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(rowBg)
            .padding(horizontal = 8.dp, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = line.oldLine?.toString() ?: "",
            style = BeepMonoSmall,
            color = colors.dim,
            textAlign = TextAlign.End,
            modifier = Modifier.width(32.dp),
        )
        Spacer(modifier = Modifier.width(6.dp))
        Text(
            text = line.newLine?.toString() ?: "",
            style = BeepMonoSmall,
            color = colors.dim,
            textAlign = TextAlign.End,
            modifier = Modifier.width(32.dp),
        )
        Spacer(modifier = Modifier.width(8.dp))
        Text(
            text = if (prefix.isEmpty()) line.text else "$prefix${line.text}",
            style = BeepMonoCode,
            color = textColor,
            softWrap = false,
        )
    }
    Spacer(modifier = Modifier.height(0.dp))
}
