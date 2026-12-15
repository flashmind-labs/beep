package com.flashmind.beep.core

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import com.flashmind.beep.theme.ThemePreference
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.security.MessageDigest

@Immutable
data class BeepUiState(
    val banner: MobileMeshBanner = MobileMeshBanner.Opening,
    val machines: List<MobileMachine> = emptyList(),
    val projects: List<MobileProject> = emptyList(),
    val sessions: List<MobileSessionRow> = emptyList(),
    val openSession: MobileSessionDetail? = null,
    val openDiff: MobileWorktreeDiff? = null,
    val models: List<MobileModelChoice> = emptyList(),
    val selectedProjectId: String? = null,
    val selectedModel: MobileModelChoice? = null,
    val selectedMachineId: String? = null,
    val snoozedUpdatedMs: Map<String, Long> = emptyMap(),
    val themePreference: ThemePreference = ThemePreference.DARK,
    val notificationsEnabled: Boolean = true,
    val needsYouNotificationsOnly: Boolean = true,
    val hapticsEnabled: Boolean = true,
    val noticeMessage: String? = null,
    val errorMessage: String? = null,
) {
    fun isSnoozed(row: MobileSessionRow): Boolean {
        val key = "${row.machineId}:${row.id}"
        val snoozedAt = snoozedUpdatedMs[key] ?: return false
        return row.updatedMs <= snoozedAt
    }

    val needsYouSessions: List<MobileSessionRow>
        get() = sessions.filter { it.status == MobileRowStatus.NEEDS_YOU && !isSnoozed(it) }

    val workingSessions: List<MobileSessionRow>
        get() = sessions.filter { it.status == MobileRowStatus.WORKING }

    val unreadFinishedSessions: List<MobileSessionRow>
        get() = sessions.filter {
            it.status == MobileRowStatus.UNREAD || it.status == MobileRowStatus.FAILED
        }

    val idleSessions: List<MobileSessionRow>
        get() = sessions.filter { it.status == MobileRowStatus.IDLE }

    val onlineMachines: List<MobileMachine>
        get() = machines.filter { it.online }

    val offlineMachines: List<MobileMachine>
        get() = machines.filter { !it.online }
}

sealed interface UiEvent {
    data class SelectSession(val machineId: String, val sessionId: String) : UiEvent
    data class SendPrompt(val machineId: String, val sessionId: String, val text: String) : UiEvent
    data class AnswerQuestion(
        val questionId: String,
        val answer: String,
        val machineId: String? = null,
        val sessionId: String? = null,
    ) : UiEvent
    data class SnoozeSession(val row: MobileSessionRow) : UiEvent
    data class StartSession(
        val prompt: String,
        val projectId: String? = null,
        val machineId: String? = null,
        val onStarted: ((machineId: String, sessionId: String) -> Unit)? = null,
    ) : UiEvent
    data class SelectProject(val projectId: String?) : UiEvent
    data class SelectModel(val model: MobileModelChoice) : UiEvent
    data class SelectTargetMachine(val machineId: String) : UiEvent
    data class PairWithTicket(val ticket: String) : UiEvent
    data class SetThemePreference(val preference: ThemePreference) : UiEvent
    data class SetNotificationsEnabled(val enabled: Boolean) : UiEvent
    data class SetNeedsYouOnly(val enabled: Boolean) : UiEvent
    data class SetHapticsEnabled(val enabled: Boolean) : UiEvent
    data object DismissNotice : UiEvent
}

class BeepViewModel(
    private val backend: BeepBackend = PreviewBeepBackend(),
    private val prefs: BeepPreferencesStore? = null,
) : ViewModel() {

    private val _uiState = MutableStateFlow(createInitialState())
    val uiState: StateFlow<BeepUiState> = _uiState.asStateFlow()

    init {
        viewModelScope.launch {
            backend.observeEvents().collect { appEvent ->
                handleAppEvent(appEvent)
            }
        }
    }

    fun onEvent(event: UiEvent) {
        when (event) {
            is UiEvent.SelectSession -> {
                backend.selectSession(event.machineId, event.sessionId)
                refreshSnapshots()
            }

            is UiEvent.SendPrompt -> {
                backend.sendPrompt(
                    MobileSendPromptRequest(
                        machineId = event.machineId,
                        sessionId = event.sessionId,
                        text = event.text,
                    ),
                )
                refreshSnapshots()
            }

            is UiEvent.AnswerQuestion -> {
                if (event.machineId != null && event.sessionId != null) {
                    answerQuestion(
                        machineId = event.machineId,
                        sessionId = event.sessionId,
                        questionId = event.questionId,
                        answer = event.answer,
                    )
                } else {
                    answerQuestion(
                        questionId = event.questionId,
                        answer = event.answer,
                    )
                }
            }

            is UiEvent.SnoozeSession -> {
                val key = "${event.row.machineId}:${event.row.id}"
                _uiState.update { state ->
                    state.copy(
                        snoozedUpdatedMs = state.snoozedUpdatedMs + (key to event.row.updatedMs),
                    )
                }
            }

            is UiEvent.StartSession -> {
                val current = _uiState.value
                val machineId = event.machineId
                    ?: current.selectedMachineId
                    ?: current.onlineMachines.firstOrNull()?.id
                    ?: current.machines.firstOrNull()?.id
                    ?: return
                val model = current.selectedModel ?: current.models.firstOrNull()
                val project = current.projects.find { it.id == (event.projectId ?: current.selectedProjectId) }
                backend.startSession(
                    MobileStartSessionRequest(
                        machineId = machineId,
                        projectId = project?.id,
                        cwd = project?.localPath,
                        agent = model?.agent ?: "claude",
                        model = model?.modelId,
                        prompt = event.prompt,
                    ),
                )
                refreshSnapshots()
                val opened = backend.openSession()?.row
                if (opened != null) {
                    event.onStarted?.invoke(opened.machineId, opened.id)
                }
            }

            is UiEvent.SelectProject -> {
                _uiState.update { it.copy(selectedProjectId = event.projectId) }
            }

            is UiEvent.SelectModel -> {
                _uiState.update { it.copy(selectedModel = event.model) }
            }

            is UiEvent.SelectTargetMachine -> {
                _uiState.update { it.copy(selectedMachineId = event.machineId) }
            }

            is UiEvent.PairWithTicket -> {
                val digest = sha256Short(event.ticket)
                prefs?.saveLastPairingTicketDigest(digest)
                backend.pairMachine(event.ticket)
            }

            is UiEvent.SetThemePreference -> {
                prefs?.writeTheme(event.preference)
                _uiState.update { it.copy(themePreference = event.preference) }
            }

            is UiEvent.SetNotificationsEnabled -> {
                prefs?.writeNotificationsEnabled(event.enabled)
                _uiState.update { it.copy(notificationsEnabled = event.enabled) }
            }

            is UiEvent.SetNeedsYouOnly -> {
                prefs?.writeNeedsYouOnly(event.enabled)
                _uiState.update { it.copy(needsYouNotificationsOnly = event.enabled) }
            }

            is UiEvent.SetHapticsEnabled -> {
                prefs?.writeHapticsEnabled(event.enabled)
                _uiState.update { it.copy(hapticsEnabled = event.enabled) }
            }

            UiEvent.DismissNotice -> {
                _uiState.update { it.copy(noticeMessage = null, errorMessage = null) }
            }
        }
    }

    fun answerQuestion(questionId: String, answer: String) {
        val openRow = _uiState.value.openSession?.row ?: backend.openSession()?.row ?: return
        answerQuestion(
            machineId = openRow.machineId,
            sessionId = openRow.id,
            questionId = questionId,
            answer = answer,
        )
    }

    fun answerQuestion(
        machineId: String,
        sessionId: String,
        questionId: String,
        answer: String,
    ) {
        backend.answerQuestion(
            machineId = machineId,
            sessionId = sessionId,
            questionId = questionId,
            answer = answer,
        )
        refreshSnapshots()
    }

    private fun createInitialState(): BeepUiState {
        val machines = backend.machines()
        val models = backend.models()
        val projects = backend.projects()
        return BeepUiState(
            banner = backend.meshBanner(),
            machines = machines,
            projects = projects,
            sessions = backend.sessions(),
            openSession = backend.openSession(),
            openDiff = backend.openDiff(),
            models = models,
            selectedProjectId = projects.firstOrNull()?.id,
            selectedModel = models.firstOrNull(),
            selectedMachineId = machines.firstOrNull { it.online }?.id ?: machines.firstOrNull()?.id,
            themePreference = prefs?.readTheme() ?: ThemePreference.DARK,
            notificationsEnabled = prefs?.readNotificationsEnabled() ?: true,
            needsYouNotificationsOnly = prefs?.readNeedsYouOnly() ?: true,
            hapticsEnabled = prefs?.readHapticsEnabled() ?: true,
        )
    }

    private fun handleAppEvent(event: MobileAppEvent) {
        when (event) {
            is MobileAppEvent.MeshStatusChanged -> {
                _uiState.update { it.copy(banner = event.banner) }
            }
            MobileAppEvent.MachinesChanged -> {
                val machines = backend.machines()
                _uiState.update { state ->
                    state.copy(
                        machines = machines,
                        selectedMachineId = state.selectedMachineId
                            ?: machines.firstOrNull { it.online }?.id
                            ?: machines.firstOrNull()?.id,
                    )
                }
            }
            MobileAppEvent.ProjectsChanged -> {
                _uiState.update { it.copy(projects = backend.projects()) }
            }
            MobileAppEvent.SessionsChanged -> {
                _uiState.update {
                    it.copy(
                        sessions = backend.sessions(),
                        openSession = backend.openSession(),
                    )
                }
            }
            is MobileAppEvent.TranscriptUpdated -> {
                _uiState.update {
                    it.copy(
                        sessions = backend.sessions(),
                        openSession = backend.openSession(),
                    )
                }
            }
            is MobileAppEvent.DiffUpdated -> {
                _uiState.update { it.copy(openDiff = backend.openDiff()) }
            }
            is MobileAppEvent.Notice -> {
                _uiState.update { it.copy(noticeMessage = event.message, errorMessage = null) }
            }
            is MobileAppEvent.Error -> {
                _uiState.update { it.copy(errorMessage = event.message) }
            }
        }
    }

    private fun refreshSnapshots() {
        _uiState.update { state ->
            state.copy(
                banner = backend.meshBanner(),
                machines = backend.machines(),
                projects = backend.projects(),
                sessions = backend.sessions(),
                openSession = backend.openSession(),
                openDiff = backend.openDiff(),
            )
        }
    }

    override fun onCleared() {
        super.onCleared()
        backend.close()
    }

    private fun sha256Short(input: String): String {
        val bytes = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return bytes.take(6).joinToString("") { "%02x".format(it) }
    }

    class Factory(
        private val backend: BeepBackend,
        private val prefs: BeepPreferencesStore?,
    ) : ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : ViewModel> create(modelClass: Class<T>): T {
            require(modelClass.isAssignableFrom(BeepViewModel::class.java)) {
                "Unsupported ViewModel class: ${modelClass.name}"
            }
            return BeepViewModel(backend = backend, prefs = prefs) as T
        }
    }
}
