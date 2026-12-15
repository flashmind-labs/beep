package com.flashmind.beep

import com.flashmind.beep.components.OpenUiNode
import com.flashmind.beep.components.TranscriptSegment
import com.flashmind.beep.components.parseOpenUi
import com.flashmind.beep.components.splitTranscriptSegments
import com.flashmind.beep.core.MobileDiffLineKind
import com.flashmind.beep.core.MobileRowStatus
import com.flashmind.beep.core.MobileSendPromptRequest
import com.flashmind.beep.core.PreviewBeepBackend
import com.flashmind.beep.core.parseUnifiedDiff
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BeepCoreTest {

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
    }
}
