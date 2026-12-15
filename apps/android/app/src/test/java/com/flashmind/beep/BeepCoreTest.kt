package com.flashmind.beep

import com.flashmind.beep.components.OpenUiNode
import com.flashmind.beep.components.TranscriptSegment
import com.flashmind.beep.components.parseOpenUi
import com.flashmind.beep.components.splitTranscriptSegments
import com.flashmind.beep.core.BeepViewModel
import com.flashmind.beep.core.MobileAppEvent
import com.flashmind.beep.core.MobileChatEntryKind
import com.flashmind.beep.core.MobileDiffLineKind
import com.flashmind.beep.core.MobileMeshBanner
import com.flashmind.beep.core.MobileRowStatus
import com.flashmind.beep.core.MobileSendPromptRequest
import com.flashmind.beep.core.MobileTodoStatus
import com.flashmind.beep.core.MobileTranscriptLoad
import com.flashmind.beep.core.PreviewBeepBackend
import com.flashmind.beep.core.UiEvent
import com.flashmind.beep.core.UniFfiBeepBackend
import com.flashmind.beep.core.parseUnifiedDiff
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BeepCoreTest {

    private val testDispatcher = UnconfinedTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun rowStatusPrecedenceMatchesAppCore() {
        assertEquals(
            MobileRowStatus.NEEDS_YOU,
            MobileRowStatus.fromFacts(needsYou = true, working = true, failed = true, unread = true),
        )
        assertEquals(
            MobileRowStatus.WORKING,
            MobileRowStatus.fromFacts(working = true, failed = true, unread = true),
        )
        assertEquals(
            MobileRowStatus.FAILED,
            MobileRowStatus.fromFacts(failed = true, unread = true),
        )
        assertEquals(
            MobileRowStatus.UNREAD,
            MobileRowStatus.fromFacts(unread = true),
        )
        assertEquals(
            MobileRowStatus.IDLE,
            MobileRowStatus.fromFacts(),
        )
    }

    @Test
    fun unifiedDiffParserTracksOldAndNewLines() {
        val raw = """
            diff --git a/src/lib.rs b/src/lib.rs
            index 111..222 100644
            --- a/src/lib.rs
            +++ b/src/lib.rs
            @@ -10,3 +10,4 @@
             fn demo() {
            -    let x = 1;
            +    let x = 2;
            +    let y = 3;
             }
        """.trimIndent()

        val diff = parseUnifiedDiff(raw, branch = "feat/test")
        assertEquals("feat/test", diff.branch)
        assertEquals(1, diff.files.size)
        assertEquals(2, diff.totalAdditions)
        assertEquals(1, diff.totalDeletions)

        val lines = diff.files.single().lines
        assertEquals(MobileDiffLineKind.HUNK_HEADER, lines[0].kind)
        assertEquals(10, lines[1].oldLine)
        assertEquals(10, lines[1].newLine)
        assertEquals(MobileDiffLineKind.REMOVED, lines[2].kind)
        assertEquals(11, lines[2].oldLine)
        assertEquals(MobileDiffLineKind.ADDED, lines[3].kind)
        assertEquals(11, lines[3].newLine)
        assertEquals(12, lines[4].newLine)
    }

    @Test
    fun openUiSplitterAndParserResolveForwardReferences() {
        val md = """
            Summary prose before block.

            ```openui
            root = Stack([head, stats])
            head = Heading("Readiness", "2 targets")
            stats = Grid([s1])
            s1 = Stat("Tests", "28 / 28", "all green", "ok")
            ```
        """.trimIndent()

        val segments = splitTranscriptSegments(md)
        assertEquals(2, segments.size)
        assertTrue(segments[0] is TranscriptSegment.Prose)
        val block = segments[1] as TranscriptSegment.OpenUiBlock
        val node = parseOpenUi(block.source)
        assertNotNull(node)
        assertTrue(node is OpenUiNode.Stack)
    }

    @Test
    fun previewBackendTransitionsNeedsYouOnReply() {
        val backend = PreviewBeepBackend()
        backend.selectSession("build-box", "sess-102")
        backend.sendPrompt(
            MobileSendPromptRequest(
                machineId = "build-box",
                sessionId = "sess-102",
                text = "Dry-run locally first",
            ),
        )
        val updated = backend.sessions().first { it.id == "sess-102" }
        assertEquals(MobileRowStatus.WORKING, updated.status)
        assertNull(backend.openSession()?.pendingQuestion)
    }

    @Test
    fun viewModelAnswersPendingQuestionAndClearsNeedsYouState() = runTest {
        val backend = PreviewBeepBackend()
        val viewModel = BeepViewModel(backend = backend)

        viewModel.onEvent(UiEvent.SelectSession("build-box", "sess-102"))
        val initialDetail = viewModel.uiState.value.openSession
        assertNotNull(initialDetail)
        val question = initialDetail?.pendingQuestion
        assertNotNull(question)
        assertEquals("1", question?.id)
        assertEquals(3, question?.options?.size)
        assertTrue(question?.allowFreeText == true)

        // Blank answer emits an error and keeps pendingQuestion intact.
        viewModel.answerQuestion(questionId = "1", answer = "   ")
        assertNotNull(viewModel.uiState.value.openSession?.pendingQuestion)
        assertEquals("Answer cannot be empty.", viewModel.uiState.value.errorMessage)

        // Answering with an option id clears pendingQuestion, logs a system note, and transitions to WORKING.
        viewModel.answerQuestion(questionId = "1", answer = "allow_dry_run")
        val after = viewModel.uiState.value.openSession
        assertNotNull(after)
        assertNull(after?.pendingQuestion)
        assertEquals(MobileRowStatus.WORKING, after?.row?.status)
        assertTrue(viewModel.uiState.value.needsYouSessions.none { it.id == "sess-102" })
        assertEquals(
            0,
            viewModel.uiState.value.projects.first { it.id == "proj-acme-widget" }.needsYouCount,
        )

        val lastEntry = after?.entries?.last()
        assertEquals(MobileChatEntryKind.SystemNote, lastEntry?.kind)
        assertEquals("Answered: allow_dry_run", lastEntry?.markdown)
    }

    @Test
    fun uniFfiBackendMapsPendingQuestionUnsignedCountsAndAnswers() = runTest {
        var capturedListener: uniffi.beep_mobile_ffi.MobileUiListener? = null
        var recordedAnswer: List<String>? = null

        val fakeCore = object : uniffi.beep_mobile_ffi.BeepMobileCoreInterface {
            override fun meshBanner(): uniffi.beep_mobile_ffi.MobileMeshBanner =
                uniffi.beep_mobile_ffi.MobileMeshBanner.Ready(
                    machineName = "build-box",
                    onlineMachines = 3u,
                )

            override fun machines(): List<uniffi.beep_mobile_ffi.MobileMachine> = listOf(
                uniffi.beep_mobile_ffi.MobileMachine(
                    id = "build-box",
                    name = "build-box",
                    online = true,
                    isLocal = false,
                    runningSessions = 2u,
                ),
            )

            override fun projects(): List<uniffi.beep_mobile_ffi.MobileProject> = listOf(
                uniffi.beep_mobile_ffi.MobileProject(
                    id = "proj-1",
                    name = "acme/widget",
                    localPath = "/srv/project/widget",
                    group = "Core",
                    activeCount = UInt.MAX_VALUE,
                    needsYouCount = 1u,
                ),
            )

            override fun sessions(): List<uniffi.beep_mobile_ffi.MobileSessionRow> = listOf(
                sampleFfiRow(),
            )

            override fun openSession(): uniffi.beep_mobile_ffi.MobileSessionDetail =
                uniffi.beep_mobile_ffi.MobileSessionDetail(
                    row = sampleFfiRow(),
                    entries = listOf(
                        uniffi.beep_mobile_ffi.MobileChatEntry(
                            id = "e-1",
                            kind = uniffi.beep_mobile_ffi.MobileChatEntryKind.Assistant(
                                agent = "codex",
                                model = "gpt-5.4",
                                tools = listOf(
                                    uniffi.beep_mobile_ffi.MobileToolStep(
                                        id = "t-1",
                                        label = "cargo test --workspace",
                                        detail = "waiting",
                                        running = true,
                                        failed = false,
                                    ),
                                ),
                            ),
                            markdown = "Approval required before running workspace tests.",
                            timestampLabel = "now",
                        ),
                    ),
                    todos = listOf(
                        uniffi.beep_mobile_ffi.MobileTodoItem(
                            text = "Run test suite",
                            status = uniffi.beep_mobile_ffi.MobileTodoStatus.IN_PROGRESS,
                        ),
                    ),
                    load = uniffi.beep_mobile_ffi.MobileTranscriptLoad.Loaded,
                    canReply = true,
                    pendingQuestion = uniffi.beep_mobile_ffi.MobilePendingQuestion(
                        id = "q-42",
                        text = "Run cargo test --workspace",
                        detail = "cargo test --workspace --no-fail-fast",
                        options = listOf(
                            uniffi.beep_mobile_ffi.MobileQuestionOption(
                                id = "allow_once",
                                label = "Allow once",
                                description = "Run this command once",
                            ),
                            uniffi.beep_mobile_ffi.MobileQuestionOption(
                                id = "reject_once",
                                label = "Decline",
                                description = "Skip command",
                            ),
                        ),
                        allowFreeText = true,
                    ),
                )

            override fun openDiff(): uniffi.beep_mobile_ffi.MobileWorktreeDiff =
                uniffi.beep_mobile_ffi.MobileWorktreeDiff(
                    branch = "feat/ffi",
                    files = listOf(
                        uniffi.beep_mobile_ffi.MobileDiffFile(
                            path = "src/lib.rs",
                            additions = 4u,
                            deletions = 1u,
                            lines = listOf(
                                uniffi.beep_mobile_ffi.MobileDiffLine(
                                    kind = uniffi.beep_mobile_ffi.MobileDiffLineKind.ADDED,
                                    oldLine = null,
                                    newLine = 12u,
                                    text = "pub pending_question: Option<MobilePendingQuestion>,",
                                ),
                            ),
                        ),
                    ),
                    totalAdditions = 4u,
                    totalDeletions = 1u,
                )

            override fun models(): List<uniffi.beep_mobile_ffi.MobileModelChoice> = listOf(
                uniffi.beep_mobile_ffi.MobileModelChoice(
                    agent = "codex",
                    modelId = "gpt-5.4",
                    label = "GPT-5.4",
                ),
            )

            override fun selectSession(machineId: String, sessionId: String) {}

            override fun sendPrompt(machineId: String, sessionId: String, text: String) {}

            override fun answerQuestion(
                machineId: String,
                sessionId: String,
                questionId: String,
                answer: String,
            ) {
                recordedAnswer = listOf(machineId, sessionId, questionId, answer)
            }

            override fun startSession(
                machineId: String,
                projectId: String?,
                agent: String,
                model: String?,
                prompt: String,
            ) {}

            override fun parseOpenuiJson(raw: String): String? = "{\"kind\":\"Stack\"}"

            private fun sampleFfiRow() = uniffi.beep_mobile_ffi.MobileSessionRow(
                id = "sess-99",
                machineId = "build-box",
                machineName = "build-box",
                projectId = "proj-1",
                projectName = "acme/widget",
                parentId = null,
                title = "Verify FFI contract",
                agent = "codex",
                model = "gpt-5.4",
                status = uniffi.beep_mobile_ffi.MobileRowStatus.NEEDS_YOU,
                doing = "Waiting for approval",
                updatedLabel = "1m",
                updatedMs = 1_700_000_000_000L,
                changedFiles = 1u,
                cwd = "/srv/project/widget",
                branch = "feat/ffi",
            )
        }

        val backend = UniFfiBeepBackend { listener ->
            capturedListener = listener
            fakeCore
        }

        val banner = backend.meshBanner() as MobileMeshBanner.Ready
        assertEquals("build-box", banner.machineName)
        assertEquals(3, banner.onlineMachines)

        val project = backend.projects().single()
        assertEquals(Int.MAX_VALUE, project.activeCount)
        assertEquals(1, project.needsYouCount)

        val detail = backend.openSession()
        assertNotNull(detail)
        assertEquals(MobileTranscriptLoad.Loaded, detail?.load)
        assertEquals(MobileTodoStatus.IN_PROGRESS, detail?.todos?.single()?.status)
        assertEquals("Run cargo test --workspace", detail?.row?.questionText)
        assertEquals(listOf("Allow once", "Decline"), detail?.row?.quickOptions)

        val pending = detail?.pendingQuestion
        assertNotNull(pending)
        assertEquals("q-42", pending?.id)
        assertEquals("cargo test --workspace --no-fail-fast", pending?.detail)
        assertEquals("allow_once", pending?.options?.first()?.id)
        assertTrue(pending?.allowFreeText == true)

        val diff = backend.openDiff()
        assertEquals(4, diff?.totalAdditions)
        assertEquals(12, diff?.files?.single()?.lines?.single()?.newLine)

        backend.answerQuestion("build-box", "sess-99", "q-42", "allow_once")
        assertEquals(listOf("build-box", "sess-99", "q-42", "allow_once"), recordedAnswer)

        var observedEvent: MobileAppEvent? = null
        val collectJob = backgroundScope.launch(testDispatcher) {
            observedEvent = backend.observeEvents().first()
        }
        capturedListener?.onEvent(
            uniffi.beep_mobile_ffi.MobileAppEvent.TranscriptUpdated(
                machineId = "build-box",
                sessionId = "sess-99",
            ),
        )
        collectJob.join()
        assertEquals(
            MobileAppEvent.TranscriptUpdated(machineId = "build-box", sessionId = "sess-99"),
            observedEvent,
        )
    }
}
