package com.flashmind.beep.theme

import android.app.Activity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat

enum class ThemePreference {
    SYSTEM,
    DARK,
    LIGHT,
}

/**
 * Pure achromatic Calm + Diri surface ladder with three semantic status accents:
 * - Amber (`needsYou`) only when a session requires user input or approval.
 * - Emerald (`ok`) only for running ring indicators and unread finished dots.
 * - Red (`err`) only for failures and deleted diff lines.
 */
@Immutable
data class BeepColors(
    val isDark: Boolean,
    val frame: Color,
    val sheet: Color,
    val elevated: Color,
    val activePill: Color,
    val hover: Color,
    val border: Color,
    val borderStrong: Color,
    val fg: Color,
    val muted: Color,
    val dim: Color,
    val needsYou: Color,
    val ok: Color,
    val err: Color,
    val diffAddBg: Color,
    val diffDelBg: Color,
    val primaryFill: Color,
    val primaryOnFill: Color,
)

/**
 * Pure achromatic dark ladder: #111111 -> #171717 -> #1F1F1F -> #262626.
 */
val DarkBeepColors = BeepColors(
    isDark = true,
    frame = Color(0xFF111111),
    sheet = Color(0xFF171717),
    elevated = Color(0xFF1F1F1F),
    activePill = Color(0xFF262626),
    hover = Color(0xFF1D1D1D),
    border = Color(0xFF262626),
    borderStrong = Color(0xFF363636),
    fg = Color(0xFFE7E7E7),
    muted = Color(0xFF8E8E93),
    dim = Color(0xFF636366),
    needsYou = Color(0xFFF59E0B),
    ok = Color(0xFF4CB782),
    err = Color(0xFFF87171),
    diffAddBg = Color(0xFF4CB782).copy(alpha = 0.14f),
    diffDelBg = Color(0xFFF87171).copy(alpha = 0.14f),
    primaryFill = Color(0xFFE7E7E7),
    primaryOnFill = Color(0xFF111111),
)

/**
 * Pure achromatic light ladder: #F4F4F5 -> #FAFAFA -> #FFFFFF -> #E9E9EC.
 */
val LightBeepColors = BeepColors(
    isDark = false,
    frame = Color(0xFFF4F4F5),
    sheet = Color(0xFFFAFAFA),
    elevated = Color(0xFFFFFFFF),
    activePill = Color(0xFFE9E9EC),
    hover = Color(0xFFEFEFF2),
    border = Color(0xFFE4E4E7),
    borderStrong = Color(0xFFD4D4D8),
    fg = Color(0xFF18181B),
    muted = Color(0xFF636366),
    dim = Color(0xFF8E8E93),
    needsYou = Color(0xFFD97706),
    ok = Color(0xFF2E9E68),
    err = Color(0xFFDC2626),
    diffAddBg = Color(0xFF2E9E68).copy(alpha = 0.12f),
    diffDelBg = Color(0xFFDC2626).copy(alpha = 0.11f),
    primaryFill = Color(0xFF18181B),
    primaryOnFill = Color(0xFFFAFAFA),
)

val LocalBeepColors = staticCompositionLocalOf { DarkBeepColors }

object BeepRadii {
    val Sm: Dp = 6.dp
    val Md: Dp = 8.dp
    val Lg: Dp = 12.dp
}

val BeepSansFamily: FontFamily = FontFamily.SansSerif
val BeepMonoFamily: FontFamily = FontFamily.Monospace

val BeepMonoSmall = TextStyle(
    fontFamily = BeepMonoFamily,
    fontWeight = FontWeight.Normal,
    fontSize = 11.5.sp,
    lineHeight = 16.sp,
)

val BeepMonoCode = TextStyle(
    fontFamily = BeepMonoFamily,
    fontWeight = FontWeight.Normal,
    fontSize = 12.5.sp,
    lineHeight = 18.sp,
)

/**
 * Calm typography rules:
 * - Sans-serif for all chrome, navigation, titles, and reading prose (15sp primary, 13-14sp secondary).
 * - Sentence-case section headings (13.5sp) without uppercase letter-spacing.
 * - Monospace reserved strictly for code, file paths, diffs, and numeric counts.
 */
val BeepTypography = Typography(
    headlineSmall = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 26.sp,
    ),
    titleMedium = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Medium,
        fontSize = 16.sp,
        lineHeight = 22.sp,
    ),
    titleSmall = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Medium,
        fontSize = 13.5.sp,
        lineHeight = 18.sp,
    ),
    bodyLarge = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 22.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    bodySmall = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 13.sp,
        lineHeight = 18.sp,
    ),
    labelLarge = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Medium,
        fontSize = 13.5.sp,
        lineHeight = 18.sp,
    ),
    labelMedium = TextStyle(
        fontFamily = BeepSansFamily,
        fontWeight = FontWeight.Normal,
        fontSize = 12.5.sp,
        lineHeight = 16.sp,
    ),
    labelSmall = BeepMonoSmall,
)

private val BeepShapes = Shapes(
    extraSmall = RoundedCornerShape(BeepRadii.Sm),
    small = RoundedCornerShape(BeepRadii.Sm),
    medium = RoundedCornerShape(BeepRadii.Md),
    large = RoundedCornerShape(BeepRadii.Lg),
    extraLarge = RoundedCornerShape(BeepRadii.Lg),
)

private fun BeepColors.toMaterialColorScheme(): ColorScheme {
    return if (isDark) {
        darkColorScheme(
            primary = primaryFill,
            onPrimary = primaryOnFill,
            primaryContainer = activePill,
            onPrimaryContainer = fg,
            secondary = elevated,
            onSecondary = fg,
            secondaryContainer = activePill,
            onSecondaryContainer = fg,
            tertiary = ok,
            onTertiary = frame,
            background = frame,
            onBackground = fg,
            surface = sheet,
            onSurface = fg,
            surfaceVariant = elevated,
            onSurfaceVariant = muted,
            surfaceContainerLowest = frame,
            surfaceContainerLow = sheet,
            surfaceContainer = elevated,
            surfaceContainerHigh = activePill,
            surfaceContainerHighest = activePill,
            outline = border,
            outlineVariant = borderStrong,
            error = err,
            onError = frame,
        )
    } else {
        lightColorScheme(
            primary = primaryFill,
            onPrimary = primaryOnFill,
            primaryContainer = activePill,
            onPrimaryContainer = fg,
            secondary = elevated,
            onSecondary = fg,
            secondaryContainer = activePill,
            onSecondaryContainer = fg,
            tertiary = ok,
            onTertiary = elevated,
            background = frame,
            onBackground = fg,
            surface = sheet,
            onSurface = fg,
            surfaceVariant = elevated,
            onSurfaceVariant = muted,
            surfaceContainerLowest = frame,
            surfaceContainerLow = sheet,
            surfaceContainer = elevated,
            surfaceContainerHigh = activePill,
            surfaceContainerHighest = activePill,
            outline = border,
            outlineVariant = borderStrong,
            error = err,
            onError = elevated,
        )
    }
}

object BeepTheme {
    val colors: BeepColors
        @Composable
        @ReadOnlyComposable
        get() = LocalBeepColors.current
}

@Composable
fun BeepTheme(
    themePreference: ThemePreference = ThemePreference.DARK,
    content: @Composable () -> Unit,
) {
    val useDark = when (themePreference) {
        ThemePreference.DARK -> true
        ThemePreference.LIGHT -> false
        ThemePreference.SYSTEM -> isSystemInDarkTheme()
    }
    val beepColors = if (useDark) DarkBeepColors else LightBeepColors
    val view = LocalView.current

    if (!view.isInEditMode) {
        SideEffect {
            val activity = view.context as? Activity ?: return@SideEffect
            val window = activity.window
            val controller = WindowCompat.getInsetsController(window, view)
            controller.isAppearanceLightStatusBars = !useDark
            controller.isAppearanceLightNavigationBars = !useDark
        }
    }

    CompositionLocalProvider(LocalBeepColors provides beepColors) {
        MaterialTheme(
            colorScheme = beepColors.toMaterialColorScheme(),
            typography = BeepTypography,
            shapes = BeepShapes,
            content = content,
        )
    }
}
