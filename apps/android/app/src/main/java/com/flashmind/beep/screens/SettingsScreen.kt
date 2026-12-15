package com.flashmind.beep.screens

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.UiEvent
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme
import com.flashmind.beep.theme.ThemePreference

@Composable
fun SettingsScreen(
    uiState: BeepUiState,
    onEvent: (UiEvent) -> Unit,
    onOpenQrPairing: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        onEvent(UiEvent.SetNotificationsEnabled(granted))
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
                text = "Settings",
                style = MaterialTheme.typography.headlineSmall,
                color = colors.fg,
            )
            Text(
                text = "Calm appearance, notifications, and mesh pairing",
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
        }

        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            item(key = "settings-appearance") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    CalmSectionHeader(title = "Appearance")
                    SettingsCard {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                text = "Theme",
                                style = MaterialTheme.typography.bodyLarge,
                                color = colors.fg,
                            )
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                ThemeOptionButton(
                                    label = "Dark",
                                    selected = uiState.themePreference == ThemePreference.DARK,
                                    onClick = {
                                        onEvent(UiEvent.SetThemePreference(ThemePreference.DARK))
                                    },
                                    modifier = Modifier.weight(1f),
                                )
                                ThemeOptionButton(
                                    label = "Light",
                                    selected = uiState.themePreference == ThemePreference.LIGHT,
                                    onClick = {
                                        onEvent(UiEvent.SetThemePreference(ThemePreference.LIGHT))
                                    },
                                    modifier = Modifier.weight(1f),
                                )
                                ThemeOptionButton(
                                    label = "System",
                                    selected = uiState.themePreference == ThemePreference.SYSTEM,
                                    onClick = {
                                        onEvent(UiEvent.SetThemePreference(ThemePreference.SYSTEM))
                                    },
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
            }

            item(key = "settings-notifications") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    CalmSectionHeader(title = "Notifications & haptics")
                    SettingsCard {
                        SettingsSwitchRow(
                            title = "Push notifications",
                            subtitle = "Alert when paired node sessions finish or ask a question",
                            checked = uiState.notificationsEnabled,
                            onCheckedChange = { enabled ->
                                if (enabled && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                                    notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                                } else {
                                    onEvent(UiEvent.SetNotificationsEnabled(enabled))
                                }
                            },
                        )
                        HorizontalDivider(color = colors.border, thickness = 1.dp)
                        SettingsSwitchRow(
                            title = "Needs you only",
                            subtitle = "Silence finished notifications unless input is required",
                            checked = uiState.needsYouNotificationsOnly,
                            onCheckedChange = { onEvent(UiEvent.SetNeedsYouOnly(it)) },
                        )
                        HorizontalDivider(color = colors.border, thickness = 1.dp)
                        SettingsSwitchRow(
                            title = "Haptic feedback",
                            subtitle = "Tactile response on quick replies and prompt dispatch",
                            checked = uiState.hapticsEnabled,
                            onCheckedChange = { onEvent(UiEvent.SetHapticsEnabled(it)) },
                        )
                    }
                }
            }

            item(key = "settings-mesh") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    CalmSectionHeader(title = "Mesh & security")
                    SettingsCard {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(onClick = onOpenQrPairing)
                                .padding(horizontal = 14.dp, vertical = 13.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(
                                    text = "Pair with desktop QR ticket",
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = colors.fg,
                                )
                                Text(
                                    text = "Scan a one-use 5-minute ticket",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = colors.muted,
                                )
                            }
                            Text(
                                text = "Scan",
                                style = MaterialTheme.typography.labelLarge,
                                color = colors.fg,
                            )
                        }
                        HorizontalDivider(color = colors.border, thickness = 1.dp)
                        SettingsKeyValueRow(
                            label = "Keystore storage",
                            value = "AES-256-GCM",
                        )
                        HorizontalDivider(color = colors.border, thickness = 1.dp)
                        SettingsKeyValueRow(
                            label = "Core bridge",
                            value = "BeepMobileCore (UniFFI)",
                        )
                        HorizontalDivider(color = colors.border, thickness = 1.dp)
                        SettingsKeyValueRow(
                            label = "Version",
                            value = "0.1.0 (SDK 26-35)",
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsCard(
    content: @Composable () -> Unit,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .border(1.dp, colors.border, shape),
    ) {
        content()
    }
}

@Composable
private fun ThemeOptionButton(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Md)
    Box(
        modifier = modifier
            .height(34.dp)
            .clip(shape)
            .background(if (selected) colors.activePill else colors.sheet)
            .border(
                1.dp,
                if (selected) colors.borderStrong else colors.border,
                shape,
            )
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = if (selected) colors.fg else colors.muted,
        )
    }
}

@Composable
private fun SettingsSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(horizontal = 14.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier
                .weight(1f)
                .padding(end = 12.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyLarge,
                color = colors.fg,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
        }
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = colors.primaryOnFill,
                checkedTrackColor = colors.primaryFill,
                uncheckedThumbColor = colors.muted,
                uncheckedTrackColor = colors.elevated,
                uncheckedBorderColor = colors.borderStrong,
            ),
        )
    }
}

@Composable
private fun SettingsKeyValueRow(
    label: String,
    value: String,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = colors.muted,
        )
        Text(
            text = value,
            style = BeepMonoSmall,
            color = colors.fg,
        )
    }
}
