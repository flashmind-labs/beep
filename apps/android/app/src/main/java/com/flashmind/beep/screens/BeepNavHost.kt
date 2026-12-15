package com.flashmind.beep.screens

import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import com.flashmind.beep.components.QrPairingSheet
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.UiEvent
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme

private enum class TopLevelDestination(
    val route: String,
    val label: String,
    val icon: ImageVector,
) {
    HOME("home", "Home", Icons.Outlined.Home),
    PROJECTS("projects", "Projects", Icons.Outlined.Folder),
    MACHINES("machines", "Machines", Icons.Outlined.Dns),
    SETTINGS("settings", "Settings", Icons.Outlined.Tune),
}

private const val SESSION_ROUTE_PATTERN = "session/{machineId}/{sessionId}"

private fun sessionRoute(machineId: String, sessionId: String): String =
    "session/${Uri.encode(machineId)}/${Uri.encode(sessionId)}"

@Composable
fun BeepNavHost(
    uiState: BeepUiState,
    onEvent: (UiEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val navController = rememberNavController()
    val backStackEntry by navController.currentBackStackEntryAsState()
    val currentRoute = backStackEntry?.destination?.route
    val showBottomBar = TopLevelDestination.entries.any { it.route == currentRoute }

    var showQrPairing by rememberSaveable { mutableStateOf(false) }

    Scaffold(
        modifier = modifier.fillMaxSize(),
        containerColor = colors.frame,
        contentColor = colors.fg,
        bottomBar = {
            if (showBottomBar) {
                CalmBottomNavBar(
                    currentRoute = currentRoute ?: TopLevelDestination.HOME.route,
                    hasNeedsYou = uiState.needsYouSessions.isNotEmpty(),
                    onNavigate = { destination ->
                        navController.navigate(destination.route) {
                            popUpTo(navController.graph.findStartDestination().id) {
                                saveState = true
                            }
                            launchSingleTop = true
                            restoreState = true
                        }
                    },
                )
            }
        },
    ) { innerPadding ->
        NavHost(
            navController = navController,
            startDestination = TopLevelDestination.HOME.route,
            modifier = Modifier.fillMaxSize(),
        ) {
            composable(TopLevelDestination.HOME.route) {
                HomeScreen(
                    uiState = uiState,
                    onEvent = onEvent,
                    onOpenSession = { machineId, sessionId ->
                        navController.navigate(sessionRoute(machineId, sessionId))
                    },
                    onOpenQrPairing = { showQrPairing = true },
                    modifier = Modifier
                        .statusBarsPadding()
                        .padding(bottom = innerPadding.calculateBottomPadding()),
                )
            }

            composable(TopLevelDestination.PROJECTS.route) {
                ProjectsScreen(
                    uiState = uiState,
                    onEvent = onEvent,
                    onOpenSession = { machineId, sessionId ->
                        navController.navigate(sessionRoute(machineId, sessionId))
                    },
                    modifier = Modifier
                        .statusBarsPadding()
                        .padding(bottom = innerPadding.calculateBottomPadding()),
                )
            }

            composable(TopLevelDestination.MACHINES.route) {
                MachinesScreen(
                    uiState = uiState,
                    onOpenQrPairing = { showQrPairing = true },
                    modifier = Modifier
                        .statusBarsPadding()
                        .padding(bottom = innerPadding.calculateBottomPadding()),
                )
            }

            composable(TopLevelDestination.SETTINGS.route) {
                SettingsScreen(
                    uiState = uiState,
                    onEvent = onEvent,
                    onOpenQrPairing = { showQrPairing = true },
                    modifier = Modifier
                        .statusBarsPadding()
                        .padding(bottom = innerPadding.calculateBottomPadding()),
                )
            }

            composable(
                route = SESSION_ROUTE_PATTERN,
                arguments = listOf(
                    navArgument("machineId") { type = NavType.StringType },
                    navArgument("sessionId") { type = NavType.StringType },
                ),
            ) { entry ->
                val machineId = Uri.decode(entry.arguments?.getString("machineId").orEmpty())
                val sessionId = Uri.decode(entry.arguments?.getString("sessionId").orEmpty())
                SessionChatScreen(
                    uiState = uiState,
                    machineId = machineId,
                    sessionId = sessionId,
                    onEvent = onEvent,
                    onNavigateBack = { navController.popBackStack() },
                )
            }
        }
    }

    if (showQrPairing) {
        QrPairingSheet(
            onTicketScanned = { ticket ->
                onEvent(UiEvent.PairWithTicket(ticket))
            },
            onDismiss = { showQrPairing = false },
        )
    }
}

/**
 * Calm bottom tab bar: flat frame surface, 1.dp hairline top border, tone-based active selection
 * (`#262626` dark / `#E9E9EC` light) with normal font weight (zero bold jump, zero glow).
 */
@Composable
private fun CalmBottomNavBar(
    currentRoute: String,
    hasNeedsYou: Boolean,
    onNavigate: (TopLevelDestination) -> Unit,
) {
    val colors = BeepTheme.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.frame)
            .navigationBarsPadding(),
    ) {
        HorizontalDivider(color = colors.border, thickness = 1.dp)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TopLevelDestination.entries.forEach { dest ->
                val selected = currentRoute == dest.route
                val itemShape = RoundedCornerShape(BeepRadii.Md)
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .clip(itemShape)
                        .background(if (selected) colors.activePill else Color.Transparent)
                        .clickable { onNavigate(dest) }
                        .padding(vertical = 7.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Box {
                        Icon(
                            imageVector = dest.icon,
                            contentDescription = dest.label,
                            tint = if (selected) colors.fg else colors.muted,
                            modifier = Modifier.size(20.dp),
                        )
                        if (dest == TopLevelDestination.HOME && hasNeedsYou) {
                            Box(
                                modifier = Modifier
                                    .align(Alignment.TopEnd)
                                    .size(6.dp)
                                    .clip(CircleShape)
                                    .background(colors.needsYou),
                            )
                        }
                    }
                    Text(
                        text = dest.label,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontWeight = FontWeight.Normal,
                        ),
                        color = if (selected) colors.fg else colors.muted,
                    )
                }
            }
        }
    }
}
