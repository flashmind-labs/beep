package com.flashmind.beep.core

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.Immutable
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import com.flashmind.beep.theme.ThemePreference
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow

/**
 * Single-slot status indicator matching `crates/controller/src/status.rs` (`RowStatus`).
 * Precedence: NEEDS_YOU > WORKING > FAILED > UNREAD > IDLE.
 */
enum class MobileRowStatus {
    NEEDS_YOU,
    WORKING,
    FAILED,
    UNREAD,
    IDLE,
    ;

    val animates: Boolean
        get() = this == WORKING

    val attentionLabel: String?
        get() = when (this) {
            NEEDS_YOU -> "Needs you"
            FAILED -> "Failed"
            WORKING, UNREAD, IDLE -> null
        }

    companion object {
        fun fromFacts(
            needsYou: Boolean = false,
            working: Boolean = false,
            failed: Boolean = false,
            unread: Boolean = false,
        ): MobileRowStatus = when {
            needsYou -> NEEDS_YOU
            working -> WORKING
            failed -> FAILED
            unread -> UNREAD
            else -> IDLE
        }
    }
}

/**
 * Connectivity state of the iroh mesh (`crates/controller/src/state.rs::MeshBanner`).
 */
@Immutable
sealed interface MobileMeshBanner {
    data object Opening : MobileMeshBanner
    data class Ready(val machineName: String, val onlineMachines: Int) : MobileMeshBanner
    data object Unpaired : MobileMeshBanner
    data class Failed(val reason: String) : MobileMeshBanner
}

/**
 * Paired machine summary (`crates/controller/src/state.rs::MachineSummary`).
 */
@Immutable
data class MobileMachine(
    val id: String,
    val name: String,
    val online: Boolean,
    val isLocal: Boolean,
    val runningSessions: Int,
)

/**
 * Project summary (`crates/controller/src/state.rs::ProjectSummary`).
 */
@Immutable
data class MobileProject(
    val id: String,
    val name: String,
    val localPath: String?,
    val group: String?,
    val activeCount: Int,
    val needsYouCount: Int,
)

/**
 * Session list row (`crates/controller/src/state.rs::SessionRow`).
 */
@Immutable
data class MobileSessionRow(
    val id: String,
    val machineId: String,
    val machineName: String,
    val projectId: String?,
    val projectName: String?,
    val parentId: String?,
    val title: String,
    val agent: String,
    val model: String?,
    val status: MobileRowStatus,
    val doing: String?,
    val updatedLabel: String,
    val updatedMs: Long,
    val changedFiles: Int,
    val cwd: String?,
    val branch: String?,
    val questionText: String? = null,
    val quickOptions: List<String> = emptyList(),
)

/**
 * Quiet single-line tool call step (`crates/controller/src/state.rs::ToolStep`).
 */
@Immutable
data class MobileToolStep(
    val id: String,
    val label: String,
    val detail: String?,
    val running: Boolean,
    val failed: Boolean,
)

/**
 * Collapsible todo dock status (`crates/controller/src/state.rs::TodoStatus`).
 */
enum class MobileTodoStatus {
    PENDING,
    IN_PROGRESS,
    COMPLETED,
}

/**
 * Collapsible todo dock checklist item (`crates/controller/src/state.rs::TodoItem`).
 */
@Immutable
data class MobileTodoItem(
    val text: String,
    val status: MobileTodoStatus,
)

/**
 * Chat transcript entry variant (`crates/controller/src/state.rs::ChatEntryKind`).
 */
@Immutable
sealed interface MobileChatEntryKind {
    data object User : MobileChatEntryKind
    data class Assistant(
        val agent: String,
        val model: String?,
        val tools: List<MobileToolStep>,
    ) : MobileChatEntryKind
    data object SystemNote : MobileChatEntryKind
    data object Error : MobileChatEntryKind
}

/**
 * Previewable session artifact attached to or referenced from a session.
 */
@Immutable
sealed interface SessionArtifact {
    val title: String
    val path: String

    data class HtmlPreview(
        override val title: String,
        override val path: String,
        val htmlContent: String,
    ) : SessionArtifact

    data class PdfDocument(
        override val title: String,
        override val path: String,
    ) : SessionArtifact

    data class Model3dAsset(
        override val title: String,
        override val path: String,
        val format: String = "glb",
    ) : SessionArtifact
}

/**
 * Transcript message block (`crates/controller/src/state.rs::ChatEntry`).
 */
@Immutable
data class MobileChatEntry(
    val id: String,
    val kind: MobileChatEntryKind,
    val markdown: String,
    val timestampLabel: String?,
    val artifacts: List<SessionArtifact> = emptyList(),
)

/**
 * Transcript loading state (`crates/controller/src/state.rs::TranscriptLoad`).
 */
@Immutable
sealed interface MobileTranscriptLoad {
    data object Idle : MobileTranscriptLoad
    data object Loading : MobileTranscriptLoad
    data object Loaded : MobileTranscriptLoad
    data class Failed(val reason: String) : MobileTranscriptLoad
}

/**
 * Selectable choice presented for a [MobilePendingQuestion] (`crates/controller/src/approvals.rs::QuestionOption`).
 */
@Immutable
data class MobileQuestionOption(
    val id: String,
    val label: String,
    val description: String? = null,
)

/**
 * Open permission approval or clarifying question waiting for user input on a session
 * (`crates/controller/src/approvals.rs::PendingQuestion`).
 */
@Immutable
data class MobilePendingQuestion(
    val id: String,
    val text: String,
    val detail: String? = null,
    val options: List<MobileQuestionOption> = emptyList(),
    val allowFreeText: Boolean = true,
)

/**
 * Full open session view state (`crates/controller/src/state.rs::SessionDetail`).
 */
@Immutable
data class MobileSessionDetail(
    val row: MobileSessionRow,
    val entries: List<MobileChatEntry>,
    val todos: List<MobileTodoItem>,
    val load: MobileTranscriptLoad,
    val canReply: Boolean,
    val pendingQuestion: MobilePendingQuestion? = null,
)

/**
 * Composer model picker entry (`crates/controller/src/state.rs::ModelChoice`).
 */
@Immutable
data class MobileModelChoice(
    val agent: String,
    val modelId: String,
    val label: String,
)

/**
 * Follow-up prompt payload (`crates/controller/src/state.rs::SendPromptRequest`).
 */
data class MobileSendPromptRequest(
    val machineId: String,
    val sessionId: String,
    val text: String,
)

/**
 * New session launch payload (`crates/controller/src/state.rs::StartSessionRequest`).
 */
data class MobileStartSessionRequest(
    val machineId: String,
    val projectId: String?,
    val cwd: String?,
    val agent: String,
    val model: String?,
    val prompt: String,
)

/**
 * Unified diff line kind (`crates/controller/src/diff.rs::DiffLineKind`).
 */
enum class MobileDiffLineKind {
    CONTEXT,
    ADDED,
    REMOVED,
    HUNK_HEADER,
}

/**
 * Single diff line (`crates/controller/src/diff.rs::DiffLine`).
 */
@Immutable
data class MobileDiffLine(
    val kind: MobileDiffLineKind,
    val oldLine: Int?,
    val newLine: Int?,
    val text: String,
)

/**
 * Per-file unified diff (`crates/controller/src/diff.rs::DiffFile`).
 */
@Immutable
data class MobileDiffFile(
    val path: String,
    val additions: Int,
    val deletions: Int,
    val lines: List<MobileDiffLine>,
)

/**
 * Complete worktree diff (`crates/controller/src/diff.rs::WorktreeDiff`).
 */
@Immutable
data class MobileWorktreeDiff(
    val branch: String?,
    val files: List<MobileDiffFile>,
    val totalAdditions: Int,
    val totalDeletions: Int,
)

/**
 * Push events from `BeepMobileCore` (`crates/controller/src/events.rs::AppEvent`).
 */
sealed interface MobileAppEvent {
    data class MeshStatusChanged(val banner: MobileMeshBanner) : MobileAppEvent
    data object ProjectsChanged : MobileAppEvent
    data object SessionsChanged : MobileAppEvent
    data object MachinesChanged : MobileAppEvent
    data class TranscriptUpdated(val machineId: String, val sessionId: String) : MobileAppEvent
    data class DiffUpdated(val machineId: String, val sessionId: String) : MobileAppEvent
    data class Notice(val message: String) : MobileAppEvent
    data class Error(val message: String) : MobileAppEvent
}

/**
 * Callback interface matching UniFFI `MobileUiListener`.
 */
fun interface MobileUiListener {
    fun onEvent(event: MobileAppEvent)
}

/**
 * Android backend contract mirroring `BeepMobileCore` from `crates/mobile-ffi`.
 */
interface BeepBackend : AutoCloseable {
    fun meshBanner(): MobileMeshBanner
    fun machines(): List<MobileMachine>
    fun projects(): List<MobileProject>
    fun sessions(): List<MobileSessionRow>
    fun openSession(): MobileSessionDetail?
    fun openDiff(): MobileWorktreeDiff?
    fun models(): List<MobileModelChoice>
    fun selectSession(machineId: String, sessionId: String)
    fun sendPrompt(request: MobileSendPromptRequest)
    fun answerQuestion(machineId: String, sessionId: String, questionId: String, answer: String)
    fun startSession(request: MobileStartSessionRequest)
    fun pairMachine(ticket: String)
    fun parseOpenUiJson(raw: String): String? = null
    fun observeEvents(): Flow<MobileAppEvent>
    override fun close() {}
}

/**
 * Encrypted preference store backed by Android Keystore (`androidx.security:security-crypto`).
 */
interface BeepPreferencesStore {
    fun readTheme(): ThemePreference
    fun writeTheme(pref: ThemePreference)
    fun readNotificationsEnabled(): Boolean
    fun writeNotificationsEnabled(enabled: Boolean)
    fun readNeedsYouOnly(): Boolean
    fun writeNeedsYouOnly(enabled: Boolean)
    fun readHapticsEnabled(): Boolean
    fun writeHapticsEnabled(enabled: Boolean)
    fun saveLastPairingTicketDigest(digest: String)
    fun readLastPairingTicketDigest(): String?
}

class EncryptedBeepPreferencesStore(context: Context) : BeepPreferencesStore {
    private val prefs: SharedPreferences = runCatching {
        val masterKey = MasterKey.Builder(context.applicationContext)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()
        EncryptedSharedPreferences.create(
            context.applicationContext,
            "beep_secure_prefs",
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
        )
    }.getOrElse {
        context.applicationContext.getSharedPreferences("beep_fallback_prefs", Context.MODE_PRIVATE)
    }

    override fun readTheme(): ThemePreference {
        val raw = prefs.getString(KEY_THEME, ThemePreference.DARK.name) ?: ThemePreference.DARK.name
        return runCatching { ThemePreference.valueOf(raw) }.getOrDefault(ThemePreference.DARK)
    }

    override fun writeTheme(pref: ThemePreference) {
        prefs.edit().putString(KEY_THEME, pref.name).apply()
    }

    override fun readNotificationsEnabled(): Boolean = prefs.getBoolean(KEY_NOTIFICATIONS, true)

    override fun writeNotificationsEnabled(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_NOTIFICATIONS, enabled).apply()
    }

    override fun readNeedsYouOnly(): Boolean = prefs.getBoolean(KEY_NEEDS_YOU_ONLY, true)

    override fun writeNeedsYouOnly(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_NEEDS_YOU_ONLY, enabled).apply()
    }

    override fun readHapticsEnabled(): Boolean = prefs.getBoolean(KEY_HAPTICS, true)

    override fun writeHapticsEnabled(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_HAPTICS, enabled).apply()
    }

    override fun saveLastPairingTicketDigest(digest: String) {
        prefs.edit().putString(KEY_LAST_TICKET, digest).apply()
    }

    override fun readLastPairingTicketDigest(): String? = prefs.getString(KEY_LAST_TICKET, null)

    private companion object {
        const val KEY_THEME = "theme_preference"
        const val KEY_NOTIFICATIONS = "notifications_enabled"
        const val KEY_NEEDS_YOU_ONLY = "notifications_needs_you_only"
        const val KEY_HAPTICS = "haptics_enabled"
        const val KEY_LAST_TICKET = "last_pairing_digest"
    }
}

/**
 * Pure Kotlin unified diff parser mirroring `crates/controller/src/diff.rs::parse_unified_diff`.
 */
fun parseUnifiedDiff(raw: String, branch: String? = null): MobileWorktreeDiff {
    val files = mutableListOf<MobileDiffFile>()
    var currentPath: String? = null
    var additions = 0
    var deletions = 0
    var currentLines = mutableListOf<MobileDiffLine>()
    var oldLn = 0
    var newLn = 0

    fun flushCurrent() {
        val path = currentPath ?: return
        files += MobileDiffFile(
            path = path,
            additions = additions,
            deletions = deletions,
            lines = currentLines.toList(),
        )
        currentPath = null
        additions = 0
        deletions = 0
        currentLines = mutableListOf()
    }

    for (line in raw.lineSequence()) {
        if (line.startsWith("diff --git ")) {
            flushCurrent()
            val rest = line.removePrefix("diff --git ")
            val parsedPath = rest.split(" b/").getOrElse(1) { rest }.trim('"')
            currentPath = parsedPath
            continue
        }

        if (currentPath == null) continue

        if (
            line.startsWith("index ") ||
            line.startsWith("--- ") ||
            line.startsWith("+++ ") ||
            line.startsWith("new file mode") ||
            line.startsWith("deleted file mode") ||
            line.startsWith("similarity index") ||
            line.startsWith("rename from") ||
            line.startsWith("rename to")
        ) {
            continue
        }

        if (line.startsWith("@@ ")) {
            val (o, n) = parseHunkStarts(line)
            oldLn = o
            newLn = n
            currentLines += MobileDiffLine(
                kind = MobileDiffLineKind.HUNK_HEADER,
                oldLine = null,
                newLine = null,
                text = line,
            )
            continue
        }

        when {
            line.startsWith("+") -> {
                additions += 1
                currentLines += MobileDiffLine(
                    kind = MobileDiffLineKind.ADDED,
                    oldLine = null,
                    newLine = newLn,
                    text = line.drop(1),
                )
                newLn += 1
            }
            line.startsWith("-") -> {
                deletions += 1
                currentLines += MobileDiffLine(
                    kind = MobileDiffLineKind.REMOVED,
                    oldLine = oldLn,
                    newLine = null,
                    text = line.drop(1),
                )
                oldLn += 1
            }
            line.startsWith(" ") -> {
                currentLines += MobileDiffLine(
                    kind = MobileDiffLineKind.CONTEXT,
                    oldLine = oldLn,
                    newLine = newLn,
                    text = line.drop(1),
                )
                oldLn += 1
                newLn += 1
            }
        }
    }

    flushCurrent()

    return MobileWorktreeDiff(
        branch = branch,
        files = files,
        totalAdditions = files.sumOf { it.additions },
        totalDeletions = files.sumOf { it.deletions },
    )
}

private fun parseHunkStarts(header: String): Pair<Int, Int> {
    var oldStart = 1
    var newStart = 1
    for (part in header.split(' ')) {
        if (part.startsWith("-")) {
            part.drop(1).substringBefore(',').toIntOrNull()?.let { oldStart = it }
        } else if (part.startsWith("+")) {
            part.drop(1).substringBefore(',').toIntOrNull()?.let { newStart = it }
        }
    }
    return oldStart to newStart
}

/**
 * Interactive offline backend matching `crates/controller/src/preview.rs` so Compose Previews and
 * debug builds run immediately before `scripts/android-ffi.sh` generates `uniffi.beep_mobile_ffi`.
 */
class PreviewBeepBackend : BeepBackend {
    private val lock = Any()
    private val events = MutableSharedFlow<MobileAppEvent>(extraBufferCapacity = 32)
    private var nextCounter = 300

    private var bannerState: MobileMeshBanner = MobileMeshBanner.Ready(
        machineName = "build-box",
        onlineMachines = 2,
    )

    private val machineList = mutableListOf(
        MobileMachine(
            id = "build-box",
            name = "build-box",
            online = true,
            isLocal = false,
            runningSessions = 2,
        ),
        MobileMachine(
            id = "gpu-box",
            name = "gpu-box",
            online = true,
            isLocal = false,
            runningSessions = 1,
        ),
        MobileMachine(
            id = "archive-box",
            name = "archive-box",
            online = false,
            isLocal = false,
            runningSessions = 0,
        ),
    )

    private val projectList = mutableListOf(
        MobileProject(
            id = "proj-acme-widget",
            name = "acme/widget",
            localPath = "/srv/project/widget",
            group = "Core",
            activeCount = 2,
            needsYouCount = 1,
        ),
        MobileProject(
            id = "proj-acme-docs",
            name = "acme/docs",
            localPath = "/srv/project/docs",
            group = "Core",
            activeCount = 1,
            needsYouCount = 0,
        ),
        MobileProject(
            id = "proj-acme-mobile",
            name = "acme/mobile",
            localPath = "/srv/project/mobile",
            group = "Apps",
            activeCount = 1,
            needsYouCount = 0,
        ),
    )

    private val modelList = listOf(
        MobileModelChoice(
            agent = "claude",
            modelId = "claude-sonnet-4-6",
            label = "Claude Sonnet 4.6",
        ),
        MobileModelChoice(
            agent = "claude",
            modelId = "claude-opus-4-6",
            label = "Claude Opus 4.6",
        ),
        MobileModelChoice(
            agent = "codex",
            modelId = "gpt-5.4",
            label = "GPT-5.4",
        ),
    )

    private val nowMs = System.currentTimeMillis()

    private val sessionList = mutableListOf(
        MobileSessionRow(
            id = "sess-102",
            machineId = "build-box",
            machineName = "build-box",
            projectId = "proj-acme-widget",
            projectName = "acme/widget",
            parentId = null,
            title = "Approve migration script on clean schema",
            agent = "codex",
            model = "gpt-5.4",
            status = MobileRowStatus.NEEDS_YOU,
            doing = "Waiting for schema migration target",
            updatedLabel = "3m",
            updatedMs = nowMs - 180_000L,
            changedFiles = 2,
            cwd = "/srv/project/widget",
            branch = "fix/migrations",
            questionText = "Apply 0014_calm_index.sql against staging replica or dry-run locally first?",
            quickOptions = listOf(
                "Dry-run locally first",
                "Apply to staging replica",
                "Show SQL diff",
            ),
        ),
        MobileSessionRow(
            id = "sess-101",
            machineId = "build-box",
            machineName = "build-box",
            projectId = "proj-acme-widget",
            projectName = "acme/widget",
            parentId = null,
            title = "Implement unified diff pane and hunk counters",
            agent = "claude",
            model = "claude-sonnet-4-6",
            status = MobileRowStatus.WORKING,
            doing = "Running cargo test -p beep-controller",
            updatedLabel = "now",
            updatedMs = nowMs,
            changedFiles = 2,
            cwd = "/srv/project/widget",
            branch = "feat/diff-pane",
        ),
        MobileSessionRow(
            id = "sess-103",
            machineId = "gpu-box",
            machineName = "gpu-box",
            projectId = "proj-acme-mobile",
            projectName = "acme/mobile",
            parentId = null,
            title = "Verify Filament glTF frame pacing on phone",
            agent = "claude",
            model = "claude-sonnet-4-6",
            status = MobileRowStatus.WORKING,
            doing = "Inspecting frame timings",
            updatedLabel = "1m",
            updatedMs = nowMs - 60_000L,
            changedFiles = 1,
            cwd = "/srv/project/mobile",
            branch = "feat/calm-mobile",
        ),
        MobileSessionRow(
            id = "sess-201",
            machineId = "build-box",
            machineName = "build-box",
            projectId = "proj-acme-docs",
            projectName = "acme/docs",
            parentId = null,
            title = "Architecture guide updated for Calm surfaces",
            agent = "claude",
            model = "claude-opus-4-6",
            status = MobileRowStatus.UNREAD,
            doing = null,
            updatedLabel = "14m",
            updatedMs = nowMs - 840_000L,
            changedFiles = 3,
            cwd = "/srv/project/docs",
            branch = "docs/calm-guide",
        ),
        MobileSessionRow(
            id = "sess-202",
            machineId = "build-box",
            machineName = "build-box",
            projectId = "proj-acme-docs",
            projectName = "acme/docs",
            parentId = null,
            title = "Benchmark startup latency",
            agent = "codex",
            model = "gpt-5.4",
            status = MobileRowStatus.IDLE,
            doing = null,
            updatedLabel = "2h",
            updatedMs = nowMs - 7_200_000L,
            changedFiles = 0,
            cwd = "/srv/project/docs",
            branch = "main",
        ),
    )

    private val sampleHtmlPreview = """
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
              font-family: -apple-system, BlinkMacSystemFont, sans-serif;
            }
            .card {
              border: 1px solid #262626;
              border-radius: 12px;
              padding: 16px;
              background: #171717;
              margin-bottom: 12px;
            }
            .label { color: #8E8E93; font-size: 13px; }
            .val { font-family: monospace; font-size: 20px; margin-top: 4px; color: #4CB782; }
          </style>
        </head>
        <body>
          <div class="card">
            <div class="label">Calm UI Preview Artifact</div>
            <div class="val">Frame budget: 4.2 ms</div>
          </div>
          <div class="card">
            <div class="label">Surface contrast check</div>
            <p style="font-size:14px;line-height:1.5;margin:8px 0 0;">
              Achromatic ladder (#111111 -> #171717 -> #1F1F1F -> #262626) verified across mobile viewports.
            </p>
          </div>
        </body>
        </html>
    """.trimIndent()

    private val transcripts = mutableMapOf<Pair<String, String>, Pair<MutableList<MobileChatEntry>, MutableList<MobileTodoItem>>>()

    private val pendingQuestions = mutableMapOf<Pair<String, String>, MobilePendingQuestion>()

    private val diffs = mutableMapOf<Pair<String, String>, MobileWorktreeDiff>()

    private var activeSessionKey: Pair<String, String> = "build-box" to "sess-101"

    init {
        val s101Entries = mutableListOf(
            MobileChatEntry(
                id = "entry-1",
                kind = MobileChatEntryKind.User,
                markdown = "Add hunk line numbers to the unified diff parser and report readiness metrics.",
                timestampLabel = "09:40",
            ),
            MobileChatEntry(
                id = "entry-2",
                kind = MobileChatEntryKind.Assistant(
                    agent = "claude",
                    model = "claude-sonnet-4-6",
                    tools = listOf(
                        MobileToolStep(
                            id = "tool-1",
                            label = "Read crates/controller/src/diff.rs",
                            detail = "lines 1..157",
                            running = false,
                            failed = false,
                        ),
                        MobileToolStep(
                            id = "tool-2",
                            label = "cargo test -p beep-controller",
                            detail = "28 passed",
                            running = false,
                            failed = false,
                        ),
                    ),
                ),
                markdown = """
                    Tracked `old_line` and `new_line` counters per hunk header and verified multi-file unified diffs.

                    ```openui
                    root = Stack([head, metrics, checks, acts])
                    head = Heading("Diff & viewer readiness", "2 crates verified")
                    metrics = Grid([m1, m2])
                    m1 = Stat("Unit tests", "28 / 28", "0 allocations added", "ok")
                    m2 = Stat("Frame budget", "4.2 ms", "60 fps phone target", "ok")
                    checks = List([c1, c2])
                    c1 = Row("beep-controller::diff", "old/new line numbers aligned", "pass", "ok")
                    c2 = Row("mobile-ffi", "UniFFI snapshot contract", "ready", "ok")
                    acts = Actions([a1, a2])
                    a1 = Button("Run edge-case fuzz", @ToAssistant("Run edge-case hunk header tests."), "primary")
                    a2 = Button("Summarize API", @ToAssistant("Summarize the MobileWorktreeDiff fields."), "secondary")
                    ```
                """.trimIndent(),
                timestampLabel = "09:41",
                artifacts = listOf(
                    SessionArtifact.HtmlPreview(
                        title = "calm-preview.html",
                        path = "artifacts/calm-preview.html",
                        htmlContent = sampleHtmlPreview,
                    ),
                    SessionArtifact.PdfDocument(
                        title = "release-spec.pdf",
                        path = "artifacts/release-spec.pdf",
                    ),
                    SessionArtifact.Model3dAsset(
                        title = "device-chassis.glb",
                        path = "artifacts/device-chassis.glb",
                        format = "glb",
                    ),
                ),
            ),
        )

        val s101Todos = mutableListOf(
            MobileTodoItem(
                text = "Parse hunk headers into old and new start lines",
                status = MobileTodoStatus.COMPLETED,
            ),
            MobileTodoItem(
                text = "Render unified file headers with +N -M counts",
                status = MobileTodoStatus.COMPLETED,
            ),
            MobileTodoItem(
                text = "Verify Compose diff sheet scrolling on large hunks",
                status = MobileTodoStatus.IN_PROGRESS,
            ),
        )

        val s102Entries = mutableListOf(
            MobileChatEntry(
                id = "s102-1",
                kind = MobileChatEntryKind.User,
                markdown = "Prepare the index migration for session timestamps and verify lock behavior.",
                timestampLabel = "09:34",
            ),
            MobileChatEntry(
                id = "s102-2",
                kind = MobileChatEntryKind.Assistant(
                    agent = "codex",
                    model = "gpt-5.4",
                    tools = listOf(
                        MobileToolStep(
                            id = "s102-tool-1",
                            label = "Read migrations/0014_calm_index.sql",
                            detail = "CREATE INDEX CONCURRENTLY",
                            running = false,
                            failed = false,
                        ),
                    ),
                ),
                markdown = """
                    Prepared `0014_calm_index.sql` using `CONCURRENTLY` so reads stay unblocked.

                    ```openui
                    root = Stack([warn, acts])
                    warn = Callout("warn", "Apply against staging replica or dry-run locally first?", "Approval required")
                    acts = Actions([b1, b2])
                    b1 = Button("Dry-run locally", @ToAssistant("Dry-run locally first"), "primary")
                    b2 = Button("Apply to staging", @ToAssistant("Apply to staging replica"), "secondary")
                    ```
                """.trimIndent(),
                timestampLabel = "09:36",
            ),
        )

        val s102Todos = mutableListOf(
            MobileTodoItem(
                text = "Draft non-blocking concurrent index SQL",
                status = MobileTodoStatus.COMPLETED,
            ),
            MobileTodoItem(
                text = "Confirm target environment before running migration",
                status = MobileTodoStatus.IN_PROGRESS,
            ),
        )

        transcripts["build-box" to "sess-101"] = s101Entries to s101Todos
        transcripts["build-box" to "sess-102"] = s102Entries to s102Todos

        pendingQuestions["build-box" to "sess-102"] = MobilePendingQuestion(
            id = "1",
            text = "Apply 0014_calm_index.sql against staging replica or dry-run locally first?",
            detail = "psql \$STAGING_READ_REPLICA -v ON_ERROR_STOP=1 -f migrations/0014_calm_index.sql",
            options = listOf(
                MobileQuestionOption(
                    id = "allow_dry_run",
                    label = "Dry-run locally first",
                    description = "Run migration against clean local schema",
                ),
                MobileQuestionOption(
                    id = "allow_staging",
                    label = "Apply to staging replica",
                    description = "Execute CONCURRENTLY index build on staging",
                ),
                MobileQuestionOption(
                    id = "reject_once",
                    label = "Decline",
                    description = "Skip command and reply to agent",
                ),
            ),
            allowFreeText = true,
        )

        val diffSample = parseUnifiedDiff(
            raw = """
                diff --git a/crates/controller/src/diff.rs b/crates/controller/src/diff.rs
                index 1111111..2222222 100644
                --- a/crates/controller/src/diff.rs
                +++ b/crates/controller/src/diff.rs
                @@ -38,7 +38,9 @@ pub fn parse_unified_diff(raw: &str, branch: Option<String>) -> WorktreeDiff {
                     let mut files = Vec::new();
                     let mut current: Option<DiffFile> = None;
                -    let mut line_no: u32 = 0;
                +    let mut old_ln: u32 = 0;
                +    let mut new_ln: u32 = 0;
                +
                     for line in raw.lines() {
                         if let Some(rest) = line.strip_prefix("diff --git ") {
                diff --git a/apps/android/app/src/main/java/com/flashmind/beep/components/DiffSheet.kt b/apps/android/app/src/main/java/com/flashmind/beep/components/DiffSheet.kt
                index 3333333..4444444 100644
                --- a/apps/android/app/src/main/java/com/flashmind/beep/components/DiffSheet.kt
                +++ b/apps/android/app/src/main/java/com/flashmind/beep/components/DiffSheet.kt
                @@ -12,4 +12,6 @@
                 fun DiffFileCard(file: MobileDiffFile) {
                     // Render +N -M counts in monospace without decorative glow
                +    val additionsLabel = "+${'$'}{file.additions}"
                +    val deletionsLabel = "-${'$'}{file.deletions}"
                 }
            """.trimIndent(),
            branch = "feat/diff-pane",
        )
        diffs["build-box" to "sess-101"] = diffSample
        diffs["build-box" to "sess-102"] = parseUnifiedDiff(
            raw = """
                diff --git a/migrations/0014_calm_index.sql b/migrations/0014_calm_index.sql
                new file mode 100644
                index 0000000..5555555 100644
                --- /dev/null
                +++ b/migrations/0014_calm_index.sql
                @@ -0,0 +1,4 @@
                +CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_sessions_updated_ms
                +    ON sessions (project_id, updated_ms DESC);
                +
                +ANALYZE sessions;
            """.trimIndent(),
            branch = "fix/migrations",
        )
    }

    override fun meshBanner(): MobileMeshBanner = synchronized(lock) { bannerState }

    override fun machines(): List<MobileMachine> = synchronized(lock) { machineList.toList() }

    override fun projects(): List<MobileProject> = synchronized(lock) { projectList.toList() }

    override fun sessions(): List<MobileSessionRow> = synchronized(lock) {
        sessionList.sortedByDescending { it.updatedMs }
    }

    override fun openSession(): MobileSessionDetail? = synchronized(lock) {
        val row = sessionList.find { it.machineId == activeSessionKey.first && it.id == activeSessionKey.second }
            ?: return@synchronized null
        val (entries, todos) = transcripts[activeSessionKey] ?: (mutableListOf<MobileChatEntry>() to mutableListOf())
        MobileSessionDetail(
            row = row,
            entries = entries.toList(),
            todos = todos.toList(),
            load = MobileTranscriptLoad.Loaded,
            canReply = true,
            pendingQuestion = pendingQuestions[activeSessionKey],
        )
    }

    override fun openDiff(): MobileWorktreeDiff? = synchronized(lock) {
        diffs[activeSessionKey]
    }

    override fun models(): List<MobileModelChoice> = modelList

    override fun selectSession(machineId: String, sessionId: String) {
        synchronized(lock) {
            activeSessionKey = machineId to sessionId
            val idx = sessionList.indexOfFirst { it.machineId == machineId && it.id == sessionId }
            if (idx >= 0 && sessionList[idx].status == MobileRowStatus.UNREAD) {
                sessionList[idx] = sessionList[idx].copy(status = MobileRowStatus.IDLE)
            }
            transcripts.getOrPut(activeSessionKey) {
                val row = sessionList.getOrNull(idx)
                mutableListOf(
                    MobileChatEntry(
                        id = "seed-${sessionId}",
                        kind = MobileChatEntryKind.Assistant(
                            agent = row?.agent ?: "claude",
                            model = row?.model,
                            tools = emptyList(),
                        ),
                        markdown = row?.doing ?: "Session ready. Send a follow-up instruction below.",
                        timestampLabel = row?.updatedLabel,
                    ),
                ) to mutableListOf()
            }
        }
        events.tryEmit(MobileAppEvent.SessionsChanged)
        events.tryEmit(MobileAppEvent.TranscriptUpdated(machineId, sessionId))
        events.tryEmit(MobileAppEvent.DiffUpdated(machineId, sessionId))
    }

    override fun sendPrompt(request: MobileSendPromptRequest) {
        val trimmed = request.text.trim()
        if (trimmed.isEmpty()) {
            events.tryEmit(MobileAppEvent.Error("Prompt cannot be empty"))
            return
        }

        synchronized(lock) {
            val key = request.machineId to request.sessionId
            pendingQuestions.remove(key)
            val (entries, todos) = transcripts.getOrPut(key) {
                mutableListOf<MobileChatEntry>() to mutableListOf()
            }
            nextCounter += 1
            entries += MobileChatEntry(
                id = "user-$nextCounter",
                kind = MobileChatEntryKind.User,
                markdown = trimmed,
                timestampLabel = "now",
            )
            nextCounter += 1
            val idx = sessionList.indexOfFirst {
                it.machineId == request.machineId && it.id == request.sessionId
            }
            val row = sessionList.getOrNull(idx)
            entries += MobileChatEntry(
                id = "assistant-$nextCounter",
                kind = MobileChatEntryKind.Assistant(
                    agent = row?.agent ?: "claude",
                    model = row?.model ?: "claude-sonnet-4-6",
                    tools = listOf(
                        MobileToolStep(
                            id = "tool-$nextCounter",
                            label = "Processing follow-up on ${row?.machineName ?: request.machineId}",
                            detail = trimmed.take(48),
                            running = true,
                            failed = false,
                        ),
                    ),
                ),
                markdown = "Queued on `${row?.machineName ?: request.machineId}`: $trimmed",
                timestampLabel = "now",
            )
            if (idx >= 0) {
                sessionList[idx] = sessionList[idx].copy(
                    status = MobileRowStatus.WORKING,
                    doing = trimmed.take(64),
                    updatedLabel = "now",
                    updatedMs = System.currentTimeMillis(),
                    questionText = null,
                    quickOptions = emptyList(),
                )
            }
            recomputeProjectCountsLocked()
            if (todos.isEmpty()) {
                todos += MobileTodoItem(
                    text = trimmed.take(72),
                    status = MobileTodoStatus.IN_PROGRESS,
                )
            }
        }

        events.tryEmit(MobileAppEvent.ProjectsChanged)
        events.tryEmit(MobileAppEvent.SessionsChanged)
        events.tryEmit(MobileAppEvent.TranscriptUpdated(request.machineId, request.sessionId))
    }

    override fun answerQuestion(
        machineId: String,
        sessionId: String,
        questionId: String,
        answer: String,
    ) {
        val reply = answer.trim()
        if (reply.isEmpty()) {
            events.tryEmit(MobileAppEvent.Error("Answer cannot be empty."))
            return
        }

        synchronized(lock) {
            val key = machineId to sessionId
            pendingQuestions.remove(key)
            val (entries, _) = transcripts.getOrPut(key) {
                mutableListOf<MobileChatEntry>() to mutableListOf()
            }
            nextCounter += 1
            entries += MobileChatEntry(
                id = "answer-$nextCounter",
                kind = MobileChatEntryKind.SystemNote,
                markdown = "Answered: $reply",
                timestampLabel = "just now",
            )
            val idx = sessionList.indexOfFirst { it.machineId == machineId && it.id == sessionId }
            if (idx >= 0) {
                sessionList[idx] = sessionList[idx].copy(
                    status = MobileRowStatus.WORKING,
                    updatedLabel = "just now",
                    updatedMs = System.currentTimeMillis(),
                    questionText = null,
                    quickOptions = emptyList(),
                )
            }
            recomputeProjectCountsLocked()
        }

        events.tryEmit(MobileAppEvent.ProjectsChanged)
        events.tryEmit(MobileAppEvent.SessionsChanged)
        events.tryEmit(MobileAppEvent.TranscriptUpdated(machineId, sessionId))
    }

    override fun startSession(request: MobileStartSessionRequest) {
        val trimmed = request.prompt.trim()
        if (trimmed.isEmpty()) {
            events.tryEmit(MobileAppEvent.Error("Enter a prompt to start a session"))
            return
        }

        val createdId: String
        synchronized(lock) {
            nextCounter += 1
            createdId = "sess-$nextCounter"
            val machine = machineList.find { it.id == request.machineId } ?: machineList.first()
            val project = projectList.find { it.id == request.projectId }
            val title = trimmed.lineSequence().first().take(56)
            val newRow = MobileSessionRow(
                id = createdId,
                machineId = machine.id,
                machineName = machine.name,
                projectId = project?.id,
                projectName = project?.name,
                parentId = null,
                title = title,
                agent = request.agent,
                model = request.model,
                status = MobileRowStatus.WORKING,
                doing = "Starting ${request.agent}",
                updatedLabel = "now",
                updatedMs = System.currentTimeMillis(),
                changedFiles = 0,
                cwd = request.cwd ?: project?.localPath,
                branch = "main",
            )
            sessionList.add(0, newRow)
            activeSessionKey = machine.id to createdId
            transcripts[activeSessionKey] = mutableListOf(
                MobileChatEntry(
                    id = "msg-$nextCounter-u",
                    kind = MobileChatEntryKind.User,
                    markdown = trimmed,
                    timestampLabel = "now",
                ),
                MobileChatEntry(
                    id = "msg-$nextCounter-a",
                    kind = MobileChatEntryKind.Assistant(
                        agent = request.agent,
                        model = request.model,
                        tools = listOf(
                            MobileToolStep(
                                id = "tool-$nextCounter",
                                label = "Opening workspace on ${machine.name}",
                                detail = newRow.cwd,
                                running = true,
                                failed = false,
                            ),
                        ),
                    ),
                    markdown = "Started session on `${machine.name}`.",
                    timestampLabel = "now",
                ),
            ) to mutableListOf(
                MobileTodoItem(
                    text = title,
                    status = MobileTodoStatus.IN_PROGRESS,
                ),
            )
            recomputeProjectCountsLocked()
        }

        events.tryEmit(MobileAppEvent.ProjectsChanged)
        events.tryEmit(MobileAppEvent.SessionsChanged)
        events.tryEmit(MobileAppEvent.TranscriptUpdated(activeSessionKey.first, createdId))
    }

    override fun pairMachine(ticket: String) {
        val cleaned = ticket.trim()
        if (cleaned.isEmpty()) {
            events.tryEmit(MobileAppEvent.Error("Scanned QR code did not contain a pairing ticket"))
            return
        }

        synchronized(lock) {
            nextCounter += 1
            val suffix = cleaned.takeLast(4).lowercase().filter { it.isLetterOrDigit() }.ifEmpty { "$nextCounter" }
            val hostName = "node-$suffix"
            if (machineList.none { it.name == hostName }) {
                machineList += MobileMachine(
                    id = hostName,
                    name = hostName,
                    online = true,
                    isLocal = false,
                    runningSessions = 0,
                )
            }
            val onlineCount = machineList.count { it.online }
            bannerState = MobileMeshBanner.Ready(
                machineName = hostName,
                onlineMachines = onlineCount,
            )
        }

        events.tryEmit(MobileAppEvent.MeshStatusChanged(meshBanner()))
        events.tryEmit(MobileAppEvent.MachinesChanged)
        events.tryEmit(MobileAppEvent.Notice("Paired with mesh ticket"))
    }

    override fun observeEvents(): Flow<MobileAppEvent> = events.asSharedFlow()

    private fun recomputeProjectCountsLocked() {
        for (i in projectList.indices) {
            val proj = projectList[i]
            val scoped = sessionList.filter { it.projectId == proj.id }
            projectList[i] = proj.copy(
                activeCount = scoped.count {
                    it.status == MobileRowStatus.WORKING || it.status == MobileRowStatus.NEEDS_YOU
                },
                needsYouCount = scoped.count { it.status == MobileRowStatus.NEEDS_YOU },
            )
        }
    }
}

/**
 * Production UniFFI backend delegating to `uniffi.beep_mobile_ffi.BeepMobileCore`.
 *
 * Compiles against the generated `app/src/main/java/uniffi/beep_mobile_ffi/beep_mobile_ffi.kt`
 * after running `scripts/android-ffi.sh`, and against `app/src/uniffiStub/java` before generation.
 */
class UniFfiBeepBackend private constructor(
    private val state: Holder,
) : BeepBackend {

    private class Holder(
        val events: MutableSharedFlow<MobileAppEvent>,
        @Suppress("unused")
        val listener: uniffi.beep_mobile_ffi.MobileUiListener,
        val core: uniffi.beep_mobile_ffi.BeepMobileCoreInterface,
    )

    constructor(
        dataDir: String,
        offlinePreview: Boolean = false,
    ) : this(
        createHolder { listener ->
            if (offlinePreview) {
                uniffi.beep_mobile_ffi.BeepMobileCore.startOfflinePreview(dataDir, listener)
            } else {
                uniffi.beep_mobile_ffi.BeepMobileCore.start(dataDir, listener)
            }
        },
    )

    internal constructor(
        coreFactory: (uniffi.beep_mobile_ffi.MobileUiListener) -> uniffi.beep_mobile_ffi.BeepMobileCoreInterface,
    ) : this(createHolder(coreFactory))

    override fun meshBanner(): MobileMeshBanner = state.core.meshBanner().toDomain()

    override fun machines(): List<MobileMachine> = state.core.machines().map { it.toDomain() }

    override fun projects(): List<MobileProject> = state.core.projects().map { it.toDomain() }

    override fun sessions(): List<MobileSessionRow> = state.core.sessions().map { it.toDomain() }

    override fun openSession(): MobileSessionDetail? = state.core.openSession()?.toDomain()

    override fun openDiff(): MobileWorktreeDiff? = state.core.openDiff()?.toDomain()

    override fun models(): List<MobileModelChoice> = state.core.models().map { it.toDomain() }

    override fun selectSession(machineId: String, sessionId: String) {
        state.core.selectSession(machineId, sessionId)
    }

    override fun sendPrompt(request: MobileSendPromptRequest) {
        state.core.sendPrompt(request.machineId, request.sessionId, request.text)
    }

    override fun answerQuestion(
        machineId: String,
        sessionId: String,
        questionId: String,
        answer: String,
    ) {
        state.core.answerQuestion(machineId, sessionId, questionId, answer)
    }

    override fun startSession(request: MobileStartSessionRequest) {
        state.core.startSession(
            machineId = request.machineId,
            projectId = request.projectId,
            agent = request.agent,
            model = request.model,
            prompt = request.prompt,
        )
    }

    override fun pairMachine(ticket: String) {
        val cleaned = ticket.trim()
        if (cleaned.isEmpty()) {
            state.events.tryEmit(MobileAppEvent.Error("Scanned QR code did not contain a pairing ticket"))
            return
        }
        state.events.tryEmit(MobileAppEvent.Notice("Ticket received (${cleaned.take(12)}...)"))
    }

    override fun parseOpenUiJson(raw: String): String? = state.core.parseOpenuiJson(raw)

    override fun observeEvents(): Flow<MobileAppEvent> = state.events.asSharedFlow()

    override fun close() {
        (state.core as? AutoCloseable)?.close()
    }

    private companion object {
        fun createHolder(
            coreFactory: (uniffi.beep_mobile_ffi.MobileUiListener) -> uniffi.beep_mobile_ffi.BeepMobileCoreInterface,
        ): Holder {
            val events = MutableSharedFlow<MobileAppEvent>(extraBufferCapacity = 64)
            val listener = object : uniffi.beep_mobile_ffi.MobileUiListener {
                override fun onEvent(event: uniffi.beep_mobile_ffi.MobileAppEvent) {
                    events.tryEmit(event.toDomain())
                }
            }
            val core = coreFactory(listener)
            return Holder(
                events = events,
                listener = listener,
                core = core,
            )
        }
    }
}

object BeepBackendFactory {
    /**
     * Boots [UniFfiBeepBackend] when `libbeep_mobile_ffi.so` is packaged, falling back to
     * [PreviewBeepBackend] in local debug builds before `scripts/android-ffi.sh` has run.
     */
    fun create(context: Context, offlinePreview: Boolean = false): BeepBackend {
        val dataDir = context.applicationContext.filesDir
            .resolve("beep-mesh")
            .apply { mkdirs() }
            .absolutePath
        return try {
            UniFfiBeepBackend(dataDir = dataDir, offlinePreview = offlinePreview)
        } catch (_: UnsatisfiedLinkError) {
            PreviewBeepBackend()
        } catch (_: uniffi.beep_mobile_ffi.MobileException) {
            PreviewBeepBackend()
        }
    }
}

private fun UInt.toSaturatedInt(): Int =
    if (this > Int.MAX_VALUE.toUInt()) Int.MAX_VALUE else this.toInt()

internal fun uniffi.beep_mobile_ffi.MobileRowStatus.toDomain(): MobileRowStatus = when (this) {
    uniffi.beep_mobile_ffi.MobileRowStatus.NEEDS_YOU -> MobileRowStatus.NEEDS_YOU
    uniffi.beep_mobile_ffi.MobileRowStatus.WORKING -> MobileRowStatus.WORKING
    uniffi.beep_mobile_ffi.MobileRowStatus.FAILED -> MobileRowStatus.FAILED
    uniffi.beep_mobile_ffi.MobileRowStatus.UNREAD -> MobileRowStatus.UNREAD
    uniffi.beep_mobile_ffi.MobileRowStatus.IDLE -> MobileRowStatus.IDLE
}

internal fun uniffi.beep_mobile_ffi.MobileMeshBanner.toDomain(): MobileMeshBanner = when (this) {
    uniffi.beep_mobile_ffi.MobileMeshBanner.Opening -> MobileMeshBanner.Opening
    is uniffi.beep_mobile_ffi.MobileMeshBanner.Ready -> MobileMeshBanner.Ready(
        machineName = machineName,
        onlineMachines = onlineMachines.toSaturatedInt(),
    )
    uniffi.beep_mobile_ffi.MobileMeshBanner.Unpaired -> MobileMeshBanner.Unpaired
    is uniffi.beep_mobile_ffi.MobileMeshBanner.Failed -> MobileMeshBanner.Failed(reason = reason)
}

internal fun uniffi.beep_mobile_ffi.MobileMachine.toDomain(): MobileMachine = MobileMachine(
    id = id,
    name = name,
    online = online,
    isLocal = isLocal,
    runningSessions = runningSessions.toSaturatedInt(),
)

internal fun uniffi.beep_mobile_ffi.MobileProject.toDomain(): MobileProject = MobileProject(
    id = id,
    name = name,
    localPath = localPath,
    group = group,
    activeCount = activeCount.toSaturatedInt(),
    needsYouCount = needsYouCount.toSaturatedInt(),
)

internal fun uniffi.beep_mobile_ffi.MobileSessionRow.toDomain(): MobileSessionRow = MobileSessionRow(
    id = id,
    machineId = machineId,
    machineName = machineName,
    projectId = projectId,
    projectName = projectName,
    parentId = parentId,
    title = title,
    agent = agent,
    model = model,
    status = status.toDomain(),
    doing = doing,
    updatedLabel = updatedLabel,
    updatedMs = updatedMs,
    changedFiles = changedFiles.toSaturatedInt(),
    cwd = cwd,
    branch = branch,
)

internal fun uniffi.beep_mobile_ffi.MobileToolStep.toDomain(): MobileToolStep = MobileToolStep(
    id = id,
    label = label,
    detail = detail,
    running = running,
    failed = failed,
)

internal fun uniffi.beep_mobile_ffi.MobileTodoStatus.toDomain(): MobileTodoStatus = when (this) {
    uniffi.beep_mobile_ffi.MobileTodoStatus.PENDING -> MobileTodoStatus.PENDING
    uniffi.beep_mobile_ffi.MobileTodoStatus.IN_PROGRESS -> MobileTodoStatus.IN_PROGRESS
    uniffi.beep_mobile_ffi.MobileTodoStatus.COMPLETED -> MobileTodoStatus.COMPLETED
}

internal fun uniffi.beep_mobile_ffi.MobileTodoItem.toDomain(): MobileTodoItem = MobileTodoItem(
    text = text,
    status = status.toDomain(),
)

internal fun uniffi.beep_mobile_ffi.MobileChatEntryKind.toDomain(): MobileChatEntryKind = when (this) {
    uniffi.beep_mobile_ffi.MobileChatEntryKind.User -> MobileChatEntryKind.User
    is uniffi.beep_mobile_ffi.MobileChatEntryKind.Assistant -> MobileChatEntryKind.Assistant(
        agent = agent,
        model = model,
        tools = tools.map { it.toDomain() },
    )
    uniffi.beep_mobile_ffi.MobileChatEntryKind.SystemNote -> MobileChatEntryKind.SystemNote
    uniffi.beep_mobile_ffi.MobileChatEntryKind.Error -> MobileChatEntryKind.Error
}

internal fun uniffi.beep_mobile_ffi.MobileChatEntry.toDomain(): MobileChatEntry = MobileChatEntry(
    id = id,
    kind = kind.toDomain(),
    markdown = markdown,
    timestampLabel = timestampLabel,
)

internal fun uniffi.beep_mobile_ffi.MobileTranscriptLoad.toDomain(): MobileTranscriptLoad = when (this) {
    uniffi.beep_mobile_ffi.MobileTranscriptLoad.Idle -> MobileTranscriptLoad.Idle
    uniffi.beep_mobile_ffi.MobileTranscriptLoad.Loading -> MobileTranscriptLoad.Loading
    uniffi.beep_mobile_ffi.MobileTranscriptLoad.Loaded -> MobileTranscriptLoad.Loaded
    is uniffi.beep_mobile_ffi.MobileTranscriptLoad.Failed -> MobileTranscriptLoad.Failed(reason = reason)
}

internal fun uniffi.beep_mobile_ffi.MobileQuestionOption.toDomain(): MobileQuestionOption =
    MobileQuestionOption(
        id = id,
        label = label,
        description = description,
    )

internal fun uniffi.beep_mobile_ffi.MobilePendingQuestion.toDomain(): MobilePendingQuestion =
    MobilePendingQuestion(
        id = id,
        text = text,
        detail = detail,
        options = options.map { it.toDomain() },
        allowFreeText = allowFreeText,
    )

internal fun uniffi.beep_mobile_ffi.MobileSessionDetail.toDomain(): MobileSessionDetail {
    val mappedQuestion = pendingQuestion?.toDomain()
    val mappedRow = row.toDomain().let { domainRow ->
        if (mappedQuestion != null && domainRow.questionText == null) {
            domainRow.copy(
                questionText = mappedQuestion.text,
                quickOptions = mappedQuestion.options.map { it.label },
            )
        } else {
            domainRow
        }
    }
    return MobileSessionDetail(
        row = mappedRow,
        entries = entries.map { it.toDomain() },
        todos = todos.map { it.toDomain() },
        load = load.toDomain(),
        canReply = canReply,
        pendingQuestion = mappedQuestion,
    )
}

internal fun uniffi.beep_mobile_ffi.MobileDiffLineKind.toDomain(): MobileDiffLineKind = when (this) {
    uniffi.beep_mobile_ffi.MobileDiffLineKind.CONTEXT -> MobileDiffLineKind.CONTEXT
    uniffi.beep_mobile_ffi.MobileDiffLineKind.ADDED -> MobileDiffLineKind.ADDED
    uniffi.beep_mobile_ffi.MobileDiffLineKind.REMOVED -> MobileDiffLineKind.REMOVED
    uniffi.beep_mobile_ffi.MobileDiffLineKind.HUNK_HEADER -> MobileDiffLineKind.HUNK_HEADER
}

internal fun uniffi.beep_mobile_ffi.MobileDiffLine.toDomain(): MobileDiffLine = MobileDiffLine(
    kind = kind.toDomain(),
    oldLine = oldLine?.toSaturatedInt(),
    newLine = newLine?.toSaturatedInt(),
    text = text,
)

internal fun uniffi.beep_mobile_ffi.MobileDiffFile.toDomain(): MobileDiffFile = MobileDiffFile(
    path = path,
    additions = additions.toSaturatedInt(),
    deletions = deletions.toSaturatedInt(),
    lines = lines.map { it.toDomain() },
)

internal fun uniffi.beep_mobile_ffi.MobileWorktreeDiff.toDomain(): MobileWorktreeDiff = MobileWorktreeDiff(
    branch = branch,
    files = files.map { it.toDomain() },
    totalAdditions = totalAdditions.toSaturatedInt(),
    totalDeletions = totalDeletions.toSaturatedInt(),
)

internal fun uniffi.beep_mobile_ffi.MobileModelChoice.toDomain(): MobileModelChoice = MobileModelChoice(
    agent = agent,
    modelId = modelId,
    label = label,
)

internal fun uniffi.beep_mobile_ffi.MobileAppEvent.toDomain(): MobileAppEvent = when (this) {
    is uniffi.beep_mobile_ffi.MobileAppEvent.MeshStatusChanged ->
        MobileAppEvent.MeshStatusChanged(banner = banner.toDomain())
    uniffi.beep_mobile_ffi.MobileAppEvent.ProjectsChanged -> MobileAppEvent.ProjectsChanged
    uniffi.beep_mobile_ffi.MobileAppEvent.SessionsChanged -> MobileAppEvent.SessionsChanged
    uniffi.beep_mobile_ffi.MobileAppEvent.MachinesChanged -> MobileAppEvent.MachinesChanged
    is uniffi.beep_mobile_ffi.MobileAppEvent.TranscriptUpdated ->
        MobileAppEvent.TranscriptUpdated(machineId = machineId, sessionId = sessionId)
    is uniffi.beep_mobile_ffi.MobileAppEvent.DiffUpdated ->
        MobileAppEvent.DiffUpdated(machineId = machineId, sessionId = sessionId)
    is uniffi.beep_mobile_ffi.MobileAppEvent.Notice -> MobileAppEvent.Notice(message = message)
    is uniffi.beep_mobile_ffi.MobileAppEvent.Error -> MobileAppEvent.Error(message = message)
}
