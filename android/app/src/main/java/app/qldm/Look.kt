package app.qldm

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** The themes and colors of crates/ipc/src/colors.rs */
enum class Theme { System, Light, Paper, Dark, Midnight, Black }

enum class Accent(val dark: Long, val onDark: Long, val light: Long, val onLight: Long) {
    Orange(0xff7f2a, 0x1c0d02, 0xec5f00, 0x1c0d02),
    Yellow(0xf7c02c, 0x1d1400, 0xb57a00, 0x140d00),
    Red(0xff6f61, 0x240604, 0xc9352b, 0xffffff),
    Pink(0xff82b0, 0x2a0616, 0xbf3274, 0xffffff),
    Violet(0xa995ff, 0x130a33, 0x664ed8, 0xffffff),
    Blue(0x5ea8ff, 0x03162c, 0x1c69c6, 0xffffff),
    Teal(0x2fc8b4, 0x02211d, 0x0b786a, 0xffffff),
    Green(0x68d070, 0x05210a, 0x297a35, 0xffffff),
}

private fun rgb(value: Long) = Color(0xff000000 or value)

class Look(
    val isDark: Boolean,
    val bg: Color,
    val rail: Color,
    val sheet: Color,
    val up: Color,
    val up2: Color,
    val up3: Color,
    val ink: Color,
    val dim: Color,
    val faint: Color,
    val line: Color,
    val warn: Color,
    val bad: Color,
    /** The colors of the file types. The second one also marks success. */
    val colours: List<Color>,
    val isGlass: Boolean = false,
    /** The tint of glass */
    val pane: Color = sheet,
    /** The lights of the background behind glass */
    val lights: List<Color> = emptyList(),
    /** The accent color for text */
    val key: Color = ink,
) {
    /** The tint of glass with much text on it */
    val thick get() = pane.copy(alpha = 1 - (1 - pane.alpha) * 0.6f)

    /** Corner radius. Glass has rounder shapes. */
    fun round(usual: Int) = if (isGlass) (usual * 1.5f).dp else usual.dp

    /** Shape of buttons and fields, which are capsules on glass */
    fun capsule(usual: Int): Shape = if (isGlass) CircleShape else RoundedCornerShape(usual.dp)
}

private val darkColours = listOf(0xf0711cL, 0x1baf9a, 0x9085e9, 0xb59a00, 0x3987e5, 0xd55181, 0x77838a).map(::rgb)
private val lightColours = listOf(0xdd5b00L, 0x0e8f7e, 0x6a58d6, 0x927400, 0x1f74c9, 0xb23a6e, 0x7c888d).map(::rgb)

private fun dark(key: Color, bg: Long, rail: Long, sheet: Long, up: Long, up2: Long, up3: Long, ink: Long = 0xeceff0, dim: Long = 0x9aa4a8, faint: Long = 0x8a9599) =
    Look(
        true, rgb(bg), rgb(rail), rgb(sheet), rgb(up), rgb(up2), rgb(up3), rgb(ink), rgb(dim), rgb(faint),
        Color.White.copy(alpha = 0.09f), rgb(0xe6b450), rgb(0xf08a80), darkColours, key = key,
    )

private fun light(key: Color, bg: Long, rail: Long, sheet: Long, up2: Long, up3: Long, ink: Long, dim: Long, faint: Long, warn: Long) =
    Look(
        false, rgb(bg), rgb(rail), rgb(sheet), rgb(sheet), rgb(up2), rgb(up3), rgb(ink), rgb(dim), rgb(faint),
        rgb(ink).copy(alpha = 0.1f), rgb(warn), rgb(0xb3362b), lightColours, key = lerp(key, Color.Black, 0.22f),
    )

fun Theme.isDark(systemIsDark: Boolean) = if (this == Theme.System) systemIsDark else this != Theme.Light && this != Theme.Paper

private fun Theme.look(systemIsDark: Boolean, key: Color): Look = when (this) {
    Theme.System -> (if (systemIsDark) Theme.Dark else Theme.Light).look(systemIsDark, key)
    Theme.Dark -> dark(key, 0x101315, 0x0b0e0f, 0x181c1f, 0x181c1f, 0x20262a, 0x2a3136)
    Theme.Midnight -> dark(key, 0x0f1626, 0x0a0f1c, 0x172036, 0x172036, 0x1f2a45, 0x2a3757, 0xe9eefa, 0x9dabc8, 0x8f9dbb)
    Theme.Black -> dark(key, 0x000000, 0x000000, 0x121516, 0x111415, 0x1a1e20, 0x262b2e)
    Theme.Light -> light(key, 0xf7f8f8, 0xe3e7e7, 0xffffff, 0xe9ecec, 0xdde2e2, 0x14191b, 0x566165, 0x5d666a, 0x8a5a00)
    Theme.Paper -> light(key, 0xf8f3e9, 0xe9e0cf, 0xfffbf3, 0xeee6d8, 0xe3d9c7, 0x231c12, 0x5f5546, 0x625848, 0x825400)
}

private val darkGlass = listOf(0xff8a3dL, 0x1baf9a, 0xa096ee, 0xc9a92e, 0x5f9eee, 0xe57ba2, 0x98a3a9).map(::rgb)
private val lightGlass = listOf(0xc04d00L, 0x006d5c, 0x5b48c8, 0x6b5600, 0x1860a8, 0x952d5a, 0x56616a).map(::rgb)

/** The colors of `half_glassy` in crates/window/src/look.rs. `transparency` is that of the glass in percent. */
private fun Look.glassy(theme: Theme, key: Color, transparency: Int): Look {
    // At 50 percent and less, text is readable on everything that can be behind the glass.
    val part = transparency.coerceIn(0, 100) / 50f
    fun tint(half: Float) = if (part <= 1) 1 - (1 - half) * part else half * (1.5f - part / 2)
    val cool = when (theme) {
        Theme.Midnight -> rgb(0x2f55c8)
        Theme.Paper -> rgb(0xd9a441)
        else -> rgb(0x0f7f8f)
    }
    return if (isDark) {
        val strength = if (theme == Theme.Black) 0.5f else 1f
        Look(
            true, bg, rail, sheet, Color.White.copy(0.06f), Color.White.copy(0.08f), Color.White.copy(0.14f),
            rgb(0xf6f8f8), rgb(0xd6dddf), rgb(0xd2d9dc), Color.White.copy(0.14f), rgb(0xf9dc9c), rgb(0xffc4bd), darkGlass,
            true, bg.copy(tint(0.56f)), listOf(key.copy(0.42f * strength), cool.copy(0.55f * strength), key.copy(0.28f * strength)),
            key,
        )
    } else {
        Look(
            false, bg, rail, sheet, Color.White.copy(0.5f), ink.copy(0.05f), ink.copy(0.1f),
            rgb(0x0c1011), rgb(0x2f393c), rgb(0x343e41), ink.copy(0.15f), rgb(0x543600), rgb(0x7d1c14), lightGlass,
            true, Color.White.copy(tint(0.56f)), listOf(key.copy(0.3f), cool.copy(0.34f), key.copy(0.18f)),
            // Darker, to be readable on the lights
            lerp(key, Color.Black, 0.3f),
        )
    }
}

val LocalLook = staticCompositionLocalOf<Look> { error("outside of QldmTheme") }

@Composable
fun QldmTheme(prefs: Prefs, content: @Composable () -> Unit) {
    val isDark = prefs.theme.isDark(isSystemInDarkTheme())
    val key = rgb(if (isDark) prefs.accent.dark else prefs.accent.light)
    val plainLook = prefs.theme.look(isDark, key)
    val look = if (prefs.isGlass) plainLook.glassy(prefs.theme, key, prefs.transparency) else plainLook
    val onKey = rgb(if (look.isDark) prefs.accent.onDark else prefs.accent.onLight)
    val scheme = if (look.isDark) darkColorScheme() else lightColorScheme()
    val colors = scheme.copy(
        primary = key,
        onPrimary = onKey,
        primaryContainer = key,
        onPrimaryContainer = onKey,
        secondary = key,
        onSecondary = onKey,
        secondaryContainer = key.copy(alpha = if (look.isDark) 0.24f else 0.18f),
        onSecondaryContainer = look.ink,
        background = look.bg,
        onBackground = look.ink,
        surface = look.bg,
        onSurface = look.ink,
        surfaceVariant = look.up2,
        onSurfaceVariant = look.dim,
        surfaceContainerLowest = look.bg,
        surfaceContainerLow = look.sheet,
        surfaceContainer = look.rail,
        surfaceContainerHigh = look.sheet,
        surfaceContainerHighest = look.up3,
        surfaceTint = Color.Transparent,
        outline = look.faint,
        outlineVariant = look.line,
        error = look.bad,
    )
    val direction = if (Words.language.isFromRight) LayoutDirection.Rtl else LayoutDirection.Ltr
    CompositionLocalProvider(LocalLook provides look, LocalLayoutDirection provides direction) {
        // The default text of Material is spaced for small sizes.
        val texts = MaterialTheme.typography
        val plain = texts.copy(bodyLarge = texts.bodyLarge.copy(letterSpacing = 0.sp), bodyMedium = texts.bodyMedium.copy(letterSpacing = 0.sp))
        MaterialTheme(colors, typography = plain, content = content)
    }
}

/** The icons of crates/window/src/assets.rs */
private val PATHS = mapOf(
    "settings" to "M4 7h9M17 7h3M4 17h3M11 17h9M15 9.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM9 19.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z",
    "disc" to "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 14.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z",
    "film" to "M4 5h16v14H4zM10 9l5 3-5 3z",
    "prog" to "M4 5h16v14H4zM4 9h16",
    "zip" to "M5 3h14v18H5zM12 3v3M12 8v2M12 12v5",
    "doc" to "M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h6",
    "file" to "M6 3h8l4 4v14H6zM14 3v4h4",
    "picture" to "M4 5h16v14H4zM4 16l5-5 4 4 2.5-2.5L20 17M15.5 9v.1",
    "note" to "M9 18V5l10-2v13M9 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM19 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z",
    "find" to "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM16 16l4 4",
    "close" to "M7 7l10 10M17 7L7 17",
    "ok" to "M5 12.5l4.5 4.5L19 7.5",
    "folder" to "M3 6h7l2 2h9v11H3z",
    "pause" to "M9 6v12M15 6v12",
    "play" to "M8 5.5v13l10-6.5z",
    "down" to "M7 10l5 5 5-5",
    "download" to "M12 4v11M7 11l5 5 5-5M5 20h14",
    "more" to "M12 6v.1M12 12v.1M12 18v.1",
    "add" to "M12 5v14M5 12h14",
    "copy" to "M9 8h11v12H9zM15 8V4H4v12h5",
    "remove" to "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13M10.5 11v5M13.5 11v5",
    "again" to "M19.5 12a7.5 7.5 0 1 1-2.4-5.5M19.5 4v4.5H15",
    "link" to "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1",
    "open" to "M13 5h6v6M19 5l-9 9M10 6H5v13h13v-5",
    "limit" to "M4 17a8.5 8.5 0 1 1 16 0M12 15l3.5-5",
    "queue" to "M4 7h10M4 12h10M4 17h6M17 11v8M14 16l3 3 3-3",
    "crew" to "M3 5h12v9H3zM9 14v5M5 19h8M18 9h3v10h-3z",
    "share" to "M12 15V4M8 8l4-4 4 4M5 12v8h14v-8",
    "back" to "M14.5 5.5L8 12l6.5 6.5",
    "next" to "M9.5 5.5L16 12l-6.5 6.5",
    "look" to "M12 3.5c4 4.6 6 7.8 6 10.5a6 6 0 1 1-12 0c0-2.7 2-5.9 6-10.5zM12 17a3 3 0 0 0 3-3",
    "bell" to "M6 16.5V11a6 6 0 1 1 12 0v5.5l1.5 1.5h-15zM10 20.5h4",
    "info" to "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11v5.5M12 7.6v.1",
    "up" to "M7 14l5-5 5 5",
    "received" to "M12 5v14M6 13l6 6 6-6",
    "sent" to "M12 19V5M6 11l6-6 6 6",
    "first" to "M7 16l5-5 5 5M7 6h10",
    "last" to "M7 8l5 5 5-5M7 18h10",
    "key" to "M8 19.5a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM11 12.5L19 4.5M15.5 8l3 3",
    "server" to "M4 5h16v6H4zM4 13h16v6H4zM8 8v.1M8 16v.1",
    "clock" to "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5l3.5 2",
    "chart" to "M5 20v-7M12 20V5M19 20v-10",
    "edit" to "M5 19l1-4L16.5 4.5l3 3L9 18z",
)

private val made = mutableMapOf<String, ImageVector>()

fun icon(name: String): ImageVector = made.getOrPut(name) {
    ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f, autoMirror = name == "back" || name == "next").addPath(
        addPathNodes(PATHS.getValue(name)),
        stroke = SolidColor(Color.Black),
        strokeLineWidth = 1.8f,
        strokeLineCap = StrokeCap.Round,
        strokeLineJoin = StrokeJoin.Round,
    ).build()
}
