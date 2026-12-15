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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.MobileMachine
import com.flashmind.beep.core.MobileMeshBanner
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme

@Composable
fun MachinesScreen(
    uiState: BeepUiState,
    onOpenQrPairing: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val online = uiState.onlineMachines
    val offline = uiState.offlineMachines

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.frame),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "Machines",
                    style = MaterialTheme.typography.headlineSmall,
                    color = colors.fg,
                )
                val summary = when (val b = uiState.banner) {
                    MobileMeshBanner.Opening -> "Opening signed iroh mesh..."
                    is MobileMeshBanner.Ready -> "Connected via ${b.machineName}"
                    MobileMeshBanner.Unpaired -> "Scan a desktop QR ticket to pair"
                    is MobileMeshBanner.Failed -> b.reason
                }
                Text(
                    text = summary,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.muted,
                )
            }

            val btnShape = RoundedCornerShape(BeepRadii.Md)
            Box(
                modifier = Modifier
                    .height(32.dp)
                    .clip(btnShape)
                    .background(colors.primaryFill)
                    .clickable(onClick = onOpenQrPairing)
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "Pair machine",
                    style = MaterialTheme.typography.labelLarge,
                    color = colors.primaryOnFill,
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
            if (online.isNotEmpty()) {
                item(key = "online-machines") {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        CalmSectionHeader(title = "Online", count = online.size)
                        MachineGroupCard(machines = online)
                    }
                }
            }

            if (offline.isNotEmpty()) {
                item(key = "offline-machines") {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        CalmSectionHeader(title = "Offline", count = offline.size)
                        MachineGroupCard(machines = offline)
                    }
                }
            }

            item(key = "mesh-note") {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(BeepRadii.Lg))
                        .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = "Direct peer mesh",
                        style = MaterialTheme.typography.titleSmall,
                        color = colors.fg,
                    )
                    Text(
                        text = "Once paired with a 5-minute desktop ticket, your phone reaches nodes directly over signed iroh connections even while the desktop is asleep.",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.muted,
                    )
                }
            }
        }
    }
}

@Composable
private fun MachineGroupCard(machines: List<MobileMachine>) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .border(1.dp, colors.border, shape),
    ) {
        machines.forEachIndexed { index, machine ->
            if (index > 0) {
                HorizontalDivider(color = colors.border, thickness = 1.dp)
            }
            MachineRow(machine = machine)
        }
    }
}

@Composable
private fun MachineRow(machine: MobileMachine) {
    val colors = BeepTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier.size(14.dp),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(if (machine.online) colors.ok else colors.dim),
            )
        }
        Spacer(modifier = Modifier.width(10.dp))
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = machine.name,
                style = MaterialTheme.typography.bodyLarge,
                color = if (machine.online) colors.fg else colors.muted,
            )
            Text(
                text = when {
                    !machine.online -> "Offline"
                    machine.isLocal -> "Local node"
                    else -> "Paired mesh node"
                },
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
        }
        if (machine.online) {
            Text(
                text = "${machine.runningSessions} active",
                style = BeepMonoSmall,
                color = if (machine.runningSessions > 0) colors.fg else colors.dim,
            )
        }
    }
}
