package com.flashmind.beep.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.flashmind.beep.components.ProjectFace
import com.flashmind.beep.components.StatusIndicator
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.MobileProject
import com.flashmind.beep.core.MobileRowStatus
import com.flashmind.beep.core.UiEvent
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme

/**
 * Calm Projects A screen (`docs/calm-ui/plan.md`):
 * - Group chips, hairline project cards with painted `ProjectFace` and plain status summary.
 * - Project-scoped sessions filtered below the active project selection.
 */
@Composable
fun ProjectsScreen(
    uiState: BeepUiState,
    onEvent: (UiEvent) -> Unit,
    onOpenSession: (machineId: String, sessionId: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    var selectedGroup by rememberSaveable { mutableStateOf<String?>(null) }

    val groups = remember(uiState.projects) {
        uiState.projects.mapNotNull { proj ->
            proj.group ?: proj.name.substringBefore('/', "").takeIf { it.isNotBlank() }
        }.distinct()
    }

    val visibleProjects = remember(uiState.projects, selectedGroup) {
        if (selectedGroup == null) {
            uiState.projects
        } else {
            uiState.projects.filter { proj ->
                val group = proj.group ?: proj.name.substringBefore('/', "")
                group == selectedGroup
            }
        }
    }

    val activeProject = visibleProjects.find { it.id == uiState.selectedProjectId }
        ?: visibleProjects.firstOrNull()

    val scopedSessions = remember(uiState.sessions, activeProject) {
        if (activeProject == null) {
            uiState.sessions
        } else {
            uiState.sessions.filter { it.projectId == activeProject.id }
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.frame),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = "Projects",
                style = MaterialTheme.typography.headlineSmall,
                color = colors.fg,
            )
            Text(
                text = "${uiState.projects.size} shared across the mesh",
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
        }

        if (groups.size > 1) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                item(key = "group-all") {
                    CalmFilterChip(
                        label = "All",
                        selected = selectedGroup == null,
                        onClick = { selectedGroup = null },
                    )
                }
                items(groups, key = { it }) { group ->
                    CalmFilterChip(
                        label = group,
                        selected = selectedGroup == group,
                        onClick = { selectedGroup = group },
                    )
                }
            }
        }

        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(18.dp),
        ) {
            item(key = "projects-list") {
                val shape = RoundedCornerShape(BeepRadii.Lg)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(shape)
                        .border(1.dp, colors.border, shape),
                ) {
                    visibleProjects.forEachIndexed { index, project ->
                        if (index > 0) {
                            HorizontalDivider(color = colors.border, thickness = 1.dp)
                        }
                        ProjectRowItem(
                            project = project,
                            selected = project.id == activeProject?.id,
                            onClick = { onEvent(UiEvent.SelectProject(project.id)) },
                        )
                    }
                }
            }

            if (activeProject != null) {
                item(key = "scoped-header-${activeProject.id}") {
                    CalmSectionHeader(
                        title = "Sessions in ${activeProject.name}",
                        count = scopedSessions.size,
                    )
                }

                if (scopedSessions.isEmpty()) {
                    item(key = "scoped-empty") {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(BeepRadii.Lg))
                                .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                                .padding(18.dp),
                        ) {
                            Text(
                                text = "No sessions in ${activeProject.name} yet.",
                                style = MaterialTheme.typography.bodyMedium,
                                color = colors.muted,
                            )
                        }
                    }
                } else {
                    item(key = "scoped-sessions-card") {
                        CalmSessionListCard(
                            rows = scopedSessions,
                            onRowClick = { row ->
                                onEvent(UiEvent.SelectSession(row.machineId, row.id))
                                onOpenSession(row.machineId, row.id)
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ProjectRowItem(
    project: MobileProject,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = BeepTheme.colors
    val workingOnly = (project.activeCount - project.needsYouCount).coerceAtLeast(0)
    val statusSummary = when {
        project.needsYouCount > 0 && workingOnly > 0 ->
            "${project.needsYouCount} needs you, $workingOnly working"
        project.needsYouCount > 0 -> "${project.needsYouCount} needs you"
        workingOnly > 0 -> "$workingOnly working"
        else -> "Quiet"
    }
    val indicatorStatus = MobileRowStatus.fromFacts(
        needsYou = project.needsYouCount > 0,
        working = workingOnly > 0,
    )

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (selected) colors.activePill else colors.frame)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ProjectFace(projectName = project.name, size = 28.dp)
        Spacer(modifier = Modifier.width(12.dp))
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = project.name,
                style = MaterialTheme.typography.bodyLarge,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = statusSummary,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (project.needsYouCount > 0) colors.needsYou else colors.muted,
                )
                if (!project.localPath.isNullOrBlank()) {
                    Text(
                        text = project.localPath,
                        style = BeepMonoSmall,
                        color = colors.dim,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        Spacer(modifier = Modifier.width(8.dp))
        StatusIndicator(status = indicatorStatus)
    }
    Spacer(modifier = Modifier.height(0.dp))
}

@Composable
private fun CalmFilterChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Md)
    Box(
        modifier = Modifier
            .height(32.dp)
            .clip(shape)
            .background(if (selected) colors.activePill else colors.frame)
            .border(
                1.dp,
                if (selected) colors.borderStrong else colors.border,
                shape,
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = if (selected) colors.fg else colors.muted,
        )
    }
}
