package com.flashmind.beep.components

import android.provider.Settings
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.flashmind.beep.core.MobileRowStatus
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme
import kotlin.math.abs

/**
 * Fixed 14.dp single-slot status indicator matching `crates/controller/src/status.rs` and GPUI `status.rs`:
 * - NEEDS_YOU: 7.dp amber dot
 * - WORKING: crisp 10.dp emerald arc ring (rotates unless system reduced-motion is active)
 * - FAILED: 7.dp red dot
 * - UNREAD: 7.dp emerald dot
 * - IDLE: empty 14.dp spacer so headlines stay aligned on one column
 */
@Composable
fun StatusIndicator(
    status: MobileRowStatus,
    modifier: Modifier = Modifier,
) {
    val colors = BeepTheme.colors
    val context = LocalContext.current
    val animationsEnabled = remember(context) {
        runCatching {
            Settings.Global.getFloat(
                context.contentResolver,
                Settings.Global.ANIMATOR_DURATION_SCALE,
                1f,
            ) > 0f
        }.getOrDefault(true)
    }

    val description = when (status) {
        MobileRowStatus.NEEDS_YOU -> "Needs you"
        MobileRowStatus.WORKING -> "Working"
        MobileRowStatus.FAILED -> "Failed"
        MobileRowStatus.UNREAD -> "Finished unread"
        MobileRowStatus.IDLE -> "Idle"
    }

    Box(
        modifier = modifier
            .size(14.dp)
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        when (status) {
            MobileRowStatus.NEEDS_YOU -> {
                SolidDot(color = colors.needsYou)
            }
            MobileRowStatus.FAILED -> {
                SolidDot(color = colors.err)
            }
            MobileRowStatus.UNREAD -> {
                SolidDot(color = colors.ok)
            }
            MobileRowStatus.WORKING -> {
                WorkingArcRing(
                    color = colors.ok,
                    animate = animationsEnabled,
                )
            }
            MobileRowStatus.IDLE -> {
                Spacer(modifier = Modifier.size(14.dp))
            }
        }
    }
}

@Composable
private fun SolidDot(color: Color) {
    Canvas(modifier = Modifier.size(7.dp)) {
        drawCircle(color = color, radius = size.minDimension / 2f)
    }
}

@Composable
private fun WorkingArcRing(
    color: Color,
    animate: Boolean,
) {
    val angle = if (animate) {
        val transition = rememberInfiniteTransition(label = "working_ring")
        val animated by transition.animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 1100, easing = LinearEasing),
                repeatMode = RepeatMode.Restart,
            ),
            label = "working_ring_angle",
        )
        animated
    } else {
        -45f
    }

    Canvas(modifier = Modifier.size(10.dp)) {
        val strokePx = 1.5.dp.toPx()
        val diameter = size.minDimension - strokePx
        val topLeft = Offset(strokePx / 2f, strokePx / 2f)
        drawArc(
            color = color.copy(alpha = 0.22f),
            startAngle = 0f,
            sweepAngle = 360f,
            useCenter = false,
            topLeft = topLeft,
            size = Size(diameter, diameter),
            style = Stroke(width = strokePx),
        )
        drawArc(
            color = color,
            startAngle = angle,
            sweepAngle = 250f,
            useCenter = false,
            topLeft = topLeft,
            size = Size(diameter, diameter),
            style = Stroke(width = strokePx, cap = StrokeCap.Round),
        )
        drawCircle(
            color = color.copy(alpha = 0.85f),
            radius = 1.4.dp.toPx(),
        )
    }
}

/**
 * Deterministic Calm project face painted from `projectName` with restrained neutral geometry.
 * Same name produces the exact same mark across Home, Projects, and Session headers.
 */
@Composable
fun ProjectFace(
    projectName: String,
    modifier: Modifier = Modifier,
    size: Dp = 22.dp,
) {
    val colors = BeepTheme.colors
    val hash = remember(projectName) { abs(projectName.hashCode()) }
    val shapeShape = RoundedCornerShape(BeepRadii.Sm)

    Canvas(
        modifier = modifier
            .size(size)
            .clip(shapeShape)
            .background(colors.elevated)
            .border(1.dp, colors.border, shapeShape),
    ) {
        val w = this.size.width
        val h = this.size.height
        val ink = colors.fg.copy(alpha = if (colors.isDark) 0.72f else 0.68f)
        val sub = colors.muted.copy(alpha = 0.38f)
        val pattern = hash % 4
        val split = 0.35f + ((hash shr 3) % 30) / 100f

        when (pattern) {
            0 -> {
                drawRect(
                    color = sub,
                    topLeft = Offset(0f, h * split),
                    size = Size(w, h * (1f - split)),
                )
                drawCircle(
                    color = ink,
                    radius = w * 0.16f,
                    center = Offset(w * 0.34f, h * 0.36f),
                )
            }
            1 -> {
                drawRect(
                    color = sub,
                    topLeft = Offset(w * split, 0f),
                    size = Size(w * (1f - split), h),
                )
                drawLine(
                    color = ink,
                    start = Offset(w * 0.22f, h * 0.72f),
                    end = Offset(w * 0.78f, h * 0.28f),
                    strokeWidth = 1.4.dp.toPx(),
                    cap = StrokeCap.Round,
                )
            }
            2 -> {
                drawCircle(
                    color = sub,
                    radius = w * 0.34f,
                    center = Offset(w * 0.5f, h * 0.5f),
                )
                drawCircle(
                    color = ink,
                    radius = w * 0.13f,
                    center = Offset(w * 0.5f, h * 0.5f),
                )
            }
            else -> {
                drawRect(
                    color = sub,
                    topLeft = Offset(w * 0.18f, h * 0.18f),
                    size = Size(w * 0.64f, h * 0.30f),
                )
                drawLine(
                    color = ink,
                    start = Offset(w * 0.20f, h * 0.68f),
                    end = Offset(w * 0.80f, h * 0.68f),
                    strokeWidth = 1.5.dp.toPx(),
                    cap = StrokeCap.Round,
                )
            }
        }
    }
}
