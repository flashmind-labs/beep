package com.flashmind.beep.components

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
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.flashmind.beep.theme.BeepMonoCode
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme

enum class OpenUiTone {
    NEUTRAL,
    MUTED,
    MONO,
    OK,
    WARN,
    ERR,
    INFO,
    ;

    companion object {
        fun fromName(raw: String?): OpenUiTone = when (raw?.lowercase()?.trim()) {
            "ok", "pass", "success" -> OK
            "warn", "warning", "needs_you" -> WARN
            "err", "error", "danger", "fail" -> ERR
            "mono" -> MONO
            "muted" -> MUTED
            "info" -> INFO
            else -> NEUTRAL
        }
    }
}

enum class OpenUiButtonVariant {
    PRIMARY,
    SECONDARY,
    QUIET,
    DANGER,
    ;

    companion object {
        fun fromName(raw: String?): OpenUiButtonVariant = when (raw?.lowercase()?.trim()) {
            "primary" -> PRIMARY
            "quiet" -> QUIET
            "danger" -> DANGER
            else -> SECONDARY
        }
    }
}

/**
 * Declarative OpenUI AST supporting Card, StatGrid, StatusList, Table, Callout, and ActionRow.
 */
@Immutable
sealed interface OpenUiNode {
    data class Stack(
        val children: List<OpenUiNode>,
        val horizontal: Boolean = false,
    ) : OpenUiNode

    data class Card(
        val children: List<OpenUiNode>,
    ) : OpenUiNode

    data class Heading(
        val title: String,
        val subtitle: String? = null,
    ) : OpenUiNode

    data class TextBlock(
        val text: String,
        val tone: OpenUiTone = OpenUiTone.NEUTRAL,
    ) : OpenUiNode

    data object Divider : OpenUiNode

    data class StatItem(
        val label: String,
        val value: String,
        val detail: String? = null,
        val tone: OpenUiTone = OpenUiTone.NEUTRAL,
    ) : OpenUiNode

    data class StatGrid(
        val stats: List<StatItem>,
        val columns: Int = 2,
    ) : OpenUiNode

    data class StatusEntry(
        val title: String,
        val subtitle: String? = null,
        val badge: String? = null,
        val tone: OpenUiTone = OpenUiTone.NEUTRAL,
    ) : OpenUiNode

    data class StatusList(
        val rows: List<StatusEntry>,
    ) : OpenUiNode

    data class Table(
        val columns: List<String>,
        val rows: List<List<String>>,
    ) : OpenUiNode

    data class Callout(
        val tone: OpenUiTone,
        val text: String,
        val title: String? = null,
    ) : OpenUiNode

    data class ActionButton(
        val label: String,
        val prompt: String,
        val variant: OpenUiButtonVariant = OpenUiButtonVariant.SECONDARY,
    ) : OpenUiNode

    data class ActionRow(
        val buttons: List<ActionButton>,
    ) : OpenUiNode
}

/**
 * Splits a Markdown message into prose chunks and fenced `openui` declarative UI blocks.
 */
sealed interface TranscriptSegment {
    data class Prose(val markdown: String) : TranscriptSegment
    data class OpenUiBlock(val source: String) : TranscriptSegment
}

fun splitTranscriptSegments(markdown: String): List<TranscriptSegment> {
    val segments = mutableListOf<TranscriptSegment>()
    val fenceRegex = Regex("```openui\\s*\\n([\\s\\S]*?)```")
    var cursor = 0

    for (match in fenceRegex.findAll(markdown)) {
        if (match.range.first > cursor) {
            val before = markdown.substring(cursor, match.range.first).trim()
            if (before.isNotEmpty()) {
                segments += TranscriptSegment.Prose(before)
            }
        }
        val body = match.groupValues[1].trim()
        if (body.isNotEmpty()) {
            segments += TranscriptSegment.OpenUiBlock(body)
        }
        cursor = match.range.last + 1
    }

    if (cursor < markdown.length) {
        val tail = markdown.substring(cursor).trim()
        if (tail.isNotEmpty()) {
            segments += TranscriptSegment.Prose(tail)
        }
    }

    if (segments.isEmpty() && markdown.isNotBlank()) {
        segments += TranscriptSegment.Prose(markdown.trim())
    }
    return segments
}

/**
 * Renders an OpenUI Lang block natively in Calm Compose surfaces.
 */
@Composable
fun OpenUiRenderer(
    source: String,
    onAction: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val parsed = remember(source) { parseOpenUi(source) }
    if (parsed != null) {
        OpenUiRenderer(
            node = OpenUiNode.Card(listOf(parsed)),
            onAction = onAction,
            modifier = modifier,
        )
    } else {
        val colors = BeepTheme.colors
        Box(
            modifier = modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(BeepRadii.Lg))
                .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                .padding(12.dp),
        ) {
            Text(
                text = source,
                style = BeepMonoCode,
                color = colors.muted,
            )
        }
    }
}

@Composable
fun OpenUiRenderer(
    node: OpenUiNode,
    onAction: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    when (node) {
        is OpenUiNode.Card -> {
            Column(
                modifier = modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(BeepRadii.Lg))
                    .background(colors.sheet)
                    .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                node.children.forEach { child ->
                    OpenUiRenderer(node = child, onAction = onAction)
                }
            }
        }

        is OpenUiNode.Stack -> {
            if (node.horizontal) {
                Row(
                    modifier = modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    node.children.forEach { child ->
                        Box(modifier = Modifier.weight(1f, fill = false)) {
                            OpenUiRenderer(node = child, onAction = onAction)
                        }
                    }
                }
            } else {
                Column(
                    modifier = modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    node.children.forEach { child ->
                        OpenUiRenderer(node = child, onAction = onAction)
                    }
                }
            }
        }

        is OpenUiNode.Heading -> {
            Column(
                modifier = modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = node.title,
                    style = MaterialTheme.typography.titleMedium,
                    color = colors.fg,
                )
                if (!node.subtitle.isNullOrBlank()) {
                    Text(
                        text = node.subtitle,
                        style = BeepMonoSmall,
                        color = colors.muted,
                    )
                }
            }
        }

        is OpenUiNode.TextBlock -> {
            Text(
                text = node.text,
                style = if (node.tone == OpenUiTone.MONO) {
                    BeepMonoCode
                } else {
                    MaterialTheme.typography.bodyMedium
                },
                color = toneColor(node.tone),
                modifier = modifier,
            )
        }

        OpenUiNode.Divider -> {
            HorizontalDivider(color = colors.border, thickness = 1.dp)
        }

        is OpenUiNode.StatItem -> {
            StatTile(stat = node, modifier = modifier.fillMaxWidth())
        }

        is OpenUiNode.StatGrid -> {
            val cols = node.columns.coerceIn(1, 3)
            Column(
                modifier = modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                node.stats.chunked(cols).forEach { rowItems ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        rowItems.forEach { item ->
                            StatTile(
                                stat = item,
                                modifier = Modifier.weight(1f),
                            )
                        }
                        repeat(cols - rowItems.size) {
                            Spacer(modifier = Modifier.weight(1f))
                        }
                    }
                }
            }
        }

        is OpenUiNode.StatusEntry -> {
            StatusRowView(entry = node, modifier = modifier.fillMaxWidth())
        }

        is OpenUiNode.StatusList -> {
            Column(
                modifier = modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(BeepRadii.Md))
                    .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md)),
            ) {
                node.rows.forEachIndexed { index, row ->
                    if (index > 0) {
                        HorizontalDivider(color = colors.border, thickness = 1.dp)
                    }
                    StatusRowView(
                        entry = row,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 9.dp),
                    )
                }
            }
        }

        is OpenUiNode.Table -> {
            OpenUiTableView(table = node, modifier = modifier)
        }

        is OpenUiNode.Callout -> {
            val barColor = when (node.tone) {
                OpenUiTone.OK -> colors.ok
                OpenUiTone.WARN -> colors.needsYou
                OpenUiTone.ERR -> colors.err
                else -> colors.borderStrong
            }
            Row(
                modifier = modifier
                    .fillMaxWidth()
                    .height(IntrinsicSize.Min)
                    .clip(RoundedCornerShape(BeepRadii.Md))
                    .background(colors.elevated)
                    .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md)),
            ) {
                Box(
                    modifier = Modifier
                        .width(3.dp)
                        .fillMaxHeight()
                        .background(barColor),
                )
                Column(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    if (!node.title.isNullOrBlank()) {
                        Text(
                            text = node.title,
                            style = MaterialTheme.typography.titleSmall,
                            color = colors.fg,
                        )
                    }
                    Text(
                        text = node.text,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.muted,
                    )
                }
            }
        }

        is OpenUiNode.ActionButton -> {
            OpenUiButtonView(button = node, onAction = onAction, modifier = modifier)
        }

        is OpenUiNode.ActionRow -> {
            @OptIn(ExperimentalLayoutApi::class)
            FlowRow(
                modifier = modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                node.buttons.forEach { button ->
                    OpenUiButtonView(button = button, onAction = onAction)
                }
            }
        }
    }
}

@Composable
private fun StatTile(
    stat: OpenUiNode.StatItem,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(BeepRadii.Md))
            .background(colors.elevated)
            .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md))
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Text(
            text = stat.label,
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = stat.value,
            style = BeepMonoCode.copy(fontWeight = FontWeight.Medium),
            color = toneColor(stat.tone),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (!stat.detail.isNullOrBlank()) {
            Text(
                text = stat.detail,
                style = BeepMonoSmall,
                color = colors.dim,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun StatusRowView(
    entry: OpenUiNode.StatusEntry,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = entry.title,
                style = MaterialTheme.typography.bodyMedium,
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!entry.subtitle.isNullOrBlank()) {
                Text(
                    text = entry.subtitle,
                    style = BeepMonoSmall,
                    color = colors.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (!entry.badge.isNullOrBlank()) {
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = entry.badge,
                style = BeepMonoSmall,
                color = toneColor(entry.tone),
            )
        }
    }
}

@Composable
private fun OpenUiTableView(
    table: OpenUiNode.Table,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val scroll = rememberScrollState()
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(BeepRadii.Md))
            .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md))
            .horizontalScroll(scroll),
    ) {
        Row(
            modifier = Modifier
                .background(colors.elevated)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            table.columns.forEach { col ->
                Text(
                    text = col,
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.muted,
                    modifier = Modifier.widthIn(min = 88.dp),
                )
            }
        }
        table.rows.forEach { row ->
            HorizontalDivider(color = colors.border, thickness = 1.dp)
            Row(
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                row.forEach { cell ->
                    Text(
                        text = cell,
                        style = BeepMonoSmall,
                        color = colors.fg,
                        modifier = Modifier.widthIn(min = 88.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun OpenUiButtonView(
    button: OpenUiNode.ActionButton,
    onAction: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val shape = RoundedCornerShape(BeepRadii.Md)
    val (bg, fg, borderColor) = when (button.variant) {
        OpenUiButtonVariant.PRIMARY -> Triple(colors.primaryFill, colors.primaryOnFill, colors.primaryFill)
        OpenUiButtonVariant.DANGER -> Triple(colors.elevated, colors.err, colors.err.copy(alpha = 0.45f))
        OpenUiButtonVariant.QUIET -> Triple(Color.Transparent, colors.muted, colors.border)
        OpenUiButtonVariant.SECONDARY -> Triple(colors.elevated, colors.fg, colors.border)
    }

    Box(
        modifier = modifier
            .heightIn(min = 32.dp)
            .clip(shape)
            .background(bg)
            .border(1.dp, borderColor, shape)
            .clickable { onAction(button.prompt) }
            .padding(horizontal = 12.dp, vertical = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = button.label,
            style = MaterialTheme.typography.labelLarge,
            color = fg,
        )
    }
}

@Composable
private fun toneColor(tone: OpenUiTone): Color {
    val colors = BeepTheme.colors
    return when (tone) {
        OpenUiTone.OK -> colors.ok
        OpenUiTone.WARN -> colors.needsYou
        OpenUiTone.ERR -> colors.err
        OpenUiTone.MUTED -> colors.muted
        OpenUiTone.NEUTRAL, OpenUiTone.MONO, OpenUiTone.INFO -> colors.fg
    }
}

// --- OpenUI Lang lightweight recursive parser ---

private sealed interface RawExpr {
    data class Str(val value: String) : RawExpr
    data class Num(val value: String) : RawExpr
    data class Ident(val name: String) : RawExpr
    data class Arr(val items: List<RawExpr>) : RawExpr
    data class Call(val name: String, val args: List<RawExpr>) : RawExpr
    data class Action(val prompt: String) : RawExpr
}

fun parseOpenUi(source: String): OpenUiNode? {
    val defs = linkedMapOf<String, RawExpr>()
    for (rawLine in source.lineSequence()) {
        val line = rawLine.trim()
        if (line.isEmpty() || line.startsWith("#") || line.startsWith("//")) continue
        val eqIdx = line.indexOf('=')
        if (eqIdx <= 0) continue
        val id = line.substring(0, eqIdx).trim()
        val rhs = line.substring(eqIdx + 1).trim()
        val expr = ExprParser(rhs).parseExpr() ?: continue
        defs[id] = expr
    }
    val rootExpr = defs["root"] ?: defs.values.firstOrNull() ?: return null
    return evalNode(rootExpr, defs, mutableSetOf())
}

private fun evalNode(
    expr: RawExpr,
    defs: Map<String, RawExpr>,
    visiting: MutableSet<String>,
): OpenUiNode? {
    when (expr) {
        is RawExpr.Ident -> {
            if (!visiting.add(expr.name)) return null
            val target = defs[expr.name] ?: return null
            val node = evalNode(target, defs, visiting)
            visiting.remove(expr.name)
            return node
        }
        is RawExpr.Call -> {
            val args = expr.args
            fun strArg(index: Int): String? = resolveString(args.getOrNull(index), defs)
            fun listArg(index: Int): List<RawExpr> = resolveList(args.getOrNull(index), defs)

            return when (expr.name) {
                "Stack" -> {
                    val children = listArg(0).mapNotNull { evalNode(it, defs, visiting) }
                    val horizontal = strArg(1)?.equals("row", ignoreCase = true) == true
                    OpenUiNode.Stack(children = children, horizontal = horizontal)
                }
                "Card" -> {
                    val children = listArg(0).mapNotNull { evalNode(it, defs, visiting) }
                    OpenUiNode.Card(children = children)
                }
                "Heading", "CardHeader" -> {
                    val title = strArg(0) ?: return null
                    OpenUiNode.Heading(title = title, subtitle = strArg(1))
                }
                "Text" -> {
                    val text = strArg(0) ?: return null
                    OpenUiNode.TextBlock(text = text, tone = OpenUiTone.fromName(strArg(1)))
                }
                "Divider" -> OpenUiNode.Divider
                "Stat", "StatCard" -> {
                    val label = strArg(0) ?: return null
                    val value = strArg(1) ?: ""
                    OpenUiNode.StatItem(
                        label = label,
                        value = value,
                        detail = strArg(2),
                        tone = OpenUiTone.fromName(strArg(3)),
                    )
                }
                "Grid", "StatGrid" -> {
                    val items = listArg(0).mapNotNull { evalNode(it, defs, visiting) }
                    val cols = strArg(1)?.toIntOrNull() ?: 2
                    val stats = items.filterIsInstance<OpenUiNode.StatItem>()
                    if (stats.size == items.size && stats.isNotEmpty()) {
                        OpenUiNode.StatGrid(stats = stats, columns = cols)
                    } else {
                        OpenUiNode.Stack(children = items, horizontal = false)
                    }
                }
                "Row" -> {
                    val title = strArg(0) ?: return null
                    OpenUiNode.StatusEntry(
                        title = title,
                        subtitle = strArg(1),
                        badge = strArg(2),
                        tone = OpenUiTone.fromName(strArg(3)),
                    )
                }
                "KV" -> {
                    val label = strArg(0) ?: return null
                    val value = strArg(1) ?: ""
                    OpenUiNode.StatusEntry(
                        title = label,
                        subtitle = null,
                        badge = value,
                        tone = OpenUiTone.fromName(strArg(2)),
                    )
                }
                "List", "StatusList" -> {
                    val items = listArg(0).mapNotNull { evalNode(it, defs, visiting) }
                    val entries = items.filterIsInstance<OpenUiNode.StatusEntry>()
                    if (entries.isNotEmpty()) {
                        OpenUiNode.StatusList(rows = entries)
                    } else {
                        OpenUiNode.Stack(children = items)
                    }
                }
                "Table" -> {
                    val columns = listArg(0).mapNotNull { resolveString(it, defs) }
                    val rows = listArg(1).map { rowExpr ->
                        resolveList(rowExpr, defs).map { cell -> resolveString(cell, defs) ?: "" }
                    }
                    OpenUiNode.Table(columns = columns, rows = rows)
                }
                "Callout" -> {
                    val tone = OpenUiTone.fromName(strArg(0))
                    val text = strArg(1) ?: return null
                    OpenUiNode.Callout(tone = tone, text = text, title = strArg(2))
                }
                "Button" -> {
                    val label = strArg(0) ?: return null
                    val prompt = resolveActionPrompt(args.getOrNull(1), defs) ?: label
                    val variant = OpenUiButtonVariant.fromName(strArg(2))
                    OpenUiNode.ActionButton(label = label, prompt = prompt, variant = variant)
                }
                "Actions", "Buttons", "ActionRow" -> {
                    val buttons = listArg(0)
                        .mapNotNull { evalNode(it, defs, visiting) }
                        .filterIsInstance<OpenUiNode.ActionButton>()
                    OpenUiNode.ActionRow(buttons = buttons)
                }
                else -> null
            }
        }
        else -> null
    }
}

private fun resolveExpr(expr: RawExpr?, defs: Map<String, RawExpr>): RawExpr? = when (expr) {
    is RawExpr.Ident -> defs[expr.name] ?: expr
    else -> expr
}

private fun resolveString(expr: RawExpr?, defs: Map<String, RawExpr>): String? =
    when (val resolved = resolveExpr(expr, defs)) {
        is RawExpr.Str -> resolved.value
        is RawExpr.Num -> resolved.value
        is RawExpr.Ident -> if (resolved.name == "null") null else resolved.name
        else -> null
    }

private fun resolveList(expr: RawExpr?, defs: Map<String, RawExpr>): List<RawExpr> =
    when (val resolved = resolveExpr(expr, defs)) {
        is RawExpr.Arr -> resolved.items
        null -> emptyList()
        else -> listOf(resolved)
    }

private fun resolveActionPrompt(expr: RawExpr?, defs: Map<String, RawExpr>): String? =
    when (val resolved = resolveExpr(expr, defs)) {
        is RawExpr.Action -> resolved.prompt
        is RawExpr.Str -> resolved.value
        else -> null
    }

private class ExprParser(private val input: String) {
    private var pos = 0

    fun parseExpr(): RawExpr? {
        skipWs()
        if (pos >= input.length) return null
        return when (val ch = input[pos]) {
            '"' -> RawExpr.Str(readQuotedString())
            '[' -> readArray()
            '@' -> readAction()
            else -> {
                if (ch.isDigit() || ch == '-') {
                    readNumber()
                } else {
                    readIdentOrCall()
                }
            }
        }
    }

    private fun skipWs() {
        while (pos < input.length && input[pos].isWhitespace()) pos += 1
    }

    private fun readQuotedString(): String {
        pos += 1 // skip opening quote
        val sb = StringBuilder()
        while (pos < input.length) {
            val c = input[pos++]
            if (c == '\\' && pos < input.length) {
                val esc = input[pos++]
                when (esc) {
                    'n' -> sb.append('\n')
                    't' -> sb.append('\t')
                    '"' -> sb.append('"')
                    '\\' -> sb.append('\\')
                    else -> sb.append(esc)
                }
            } else if (c == '"') {
                break
            } else {
                sb.append(c)
            }
        }
        return sb.toString()
    }

    private fun readArray(): RawExpr {
        pos += 1 // '['
        val items = mutableListOf<RawExpr>()
        while (pos < input.length) {
            skipWs()
            if (pos < input.length && input[pos] == ']') {
                pos += 1
                break
            }
            val item = parseExpr() ?: break
            items += item
            skipWs()
            if (pos < input.length && input[pos] == ',') {
                pos += 1
            }
        }
        return RawExpr.Arr(items)
    }

    private fun readAction(): RawExpr {
        pos += 1 // '@'
        readWord() // ToAssistant
        skipWs()
        var prompt = ""
        if (pos < input.length && input[pos] == '(') {
            pos += 1
            skipWs()
            if (pos < input.length && input[pos] == '"') {
                prompt = readQuotedString()
            }
            skipWs()
            if (pos < input.length && input[pos] == ')') {
                pos += 1
            }
        }
        return RawExpr.Action(prompt)
    }

    private fun readNumber(): RawExpr {
        val start = pos
        if (input[pos] == '-') pos += 1
        while (pos < input.length && (input[pos].isDigit() || input[pos] == '.')) {
            pos += 1
        }
        return RawExpr.Num(input.substring(start, pos))
    }

    private fun readIdentOrCall(): RawExpr {
        val name = readWord()
        skipWs()
        if (pos < input.length && input[pos] == '(') {
            pos += 1
            val args = mutableListOf<RawExpr>()
            while (pos < input.length) {
                skipWs()
                if (pos < input.length && input[pos] == ')') {
                    pos += 1
                    break
                }
                val arg = parseExpr() ?: break
                args += arg
                skipWs()
                if (pos < input.length && input[pos] == ',') {
                    pos += 1
                }
            }
            return RawExpr.Call(name = name, args = args)
        }
        return RawExpr.Ident(name)
    }

    private fun readWord(): String {
        val start = pos
        while (pos < input.length && (input[pos].isLetterOrDigit() || input[pos] == '_')) {
            pos += 1
        }
        return input.substring(start, pos)
    }
}
