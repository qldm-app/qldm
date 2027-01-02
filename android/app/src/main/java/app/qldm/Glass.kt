package app.qldm

import android.graphics.RenderEffect
import android.graphics.RuntimeShader
import android.graphics.Shader
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.asComposeRenderEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.ceil

/** Blur needs Android 12, and the bent edges need Android 13. Before, glass is only a tint. */
val canBlur = Build.VERSION.SDK_INT >= 31

/** What is behind the glass: a recording of the page */
class Behind(val layer: GraphicsLayer) {
    var at by mutableStateOf(Offset.Zero)
}

val LocalBehind = staticCompositionLocalOf<Behind?> { null }

@Composable
fun rememberBehind(): Behind {
    val layer = rememberGraphicsLayer()
    return remember(layer) { Behind(layer) }
}

/** The page under the glass. Glass must not be inside of it. */
@Composable
fun Page(content: @Composable BoxScope.() -> Unit) {
    val look = LocalLook.current
    val behind = LocalBehind.current
    val recorded = if (behind == null || !look.isGlass || !canBlur) {
        Modifier
    } else {
        Modifier.onGloballyPositioned { behind.at = it.positionOnScreen() }.drawWithContent {
            behind.layer.record { this@drawWithContent.drawContent() }
            drawLayer(behind.layer)
        }
    }
    Box(Modifier.fillMaxSize().then(recorded).ground(look), content = content)
}

/** The background with soft lights, without which glass looks like plain gray */
private fun Modifier.ground(look: Look): Modifier = if (!look.isGlass) this else drawWithCache {
    val wide = maxOf(size.width, size.height)
    fun light(color: Color, x: Float, y: Float, radius: Float) =
        Brush.radialGradient(listOf(color, color.copy(alpha = 0f)), Offset(size.width * x, size.height * y), wide * radius)
    val lights = look.lights.let { (first, second, third) ->
        listOf(light(first, 1f, 0.04f, 0.5f), light(second, 0f, 0.42f, 0.55f), light(third, 0.9f, 0.95f, 0.5f))
    }
    onDrawBehind {
        drawRect(look.bg)
        lights.forEach { drawRect(it) }
    }
}

/** An edge of the glass that lies outside of the screen */
enum class Hidden { None, Top, Bottom }

private const val LENS = """
uniform shader page;
uniform float4 box;
uniform float radius;
uniform float depth;
uniform float bend;
uniform float light;

float outside(float2 p) {
    float2 q = abs(p - (box.xy + box.zw) * 0.5) - (box.zw - box.xy) * 0.5 + radius;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}

half4 main(float2 at) {
    float near = clamp(1.0 + outside(at) / depth, 0.0, 1.0);
    if (near <= 0.0) return page.eval(at);
    float2 way = float2(outside(at + float2(1, 0)) - outside(at - float2(1, 0)), outside(at + float2(0, 1)) - outside(at - float2(0, 1)));
    way /= max(length(way), 0.001);
    float push = (1.0 - sqrt(1.0 - near * near)) * bend;
    half4 color = page.eval(at - way * push);
    color.r = page.eval(at - way * push * 1.08).r;
    color.b = page.eval(at - way * push * 0.92).b;
    float shine = pow(near, 14.0) * light * (0.35 + 0.65 * abs(dot(way, float2(0.55, 0.835))));
    return half4(color.rgb + half3(shine) * color.a, color.a);
}
"""

@RequiresApi(33)
private fun lens(blur: RenderEffect, start: Offset, end: Offset, radius: Float, depth: Float, bend: Float, light: Float): RenderEffect {
    val shader = RuntimeShader(LENS).apply {
        setFloatUniform("box", start.x, start.y, end.x, end.y)
        setFloatUniform("radius", radius)
        setFloatUniform("depth", depth)
        setFloatUniform("bend", bend)
        setFloatUniform("light", light)
    }
    return RenderEffect.createChainEffect(RenderEffect.createRuntimeShaderEffect(shader, "page"), blur)
}

/**
 * Glass that shows the page behind it blurred, and bent at the edges.
 * `corner` must be the radius of `shape`.
 */
@Composable
fun Modifier.glass(shape: Shape, corner: Dp, tint: Color = LocalLook.current.pane, blur: Dp = 10.dp, hidden: Hidden = Hidden.None): Modifier {
    val look = LocalLook.current
    val behind = LocalBehind.current
    if (!look.isGlass) return this
    if (behind == null || !canBlur) return clip(shape).background(look.sheet).background(tint).rim(shape)
    val layer = rememberGraphicsLayer()
    var at by remember { mutableStateOf(Offset.Zero) }
    val drawn = Modifier.onGloballyPositioned { at = it.positionOnScreen() }.drawWithCache {
        // The blur needs the surroundings of the glass.
        val margin = ceil(blur.toPx() * 2)
        val radius = minOf(corner.toPx(), size.minDimension / 2)
        val out = radius + 24.dp.toPx()
        val start = Offset(margin, margin - if (hidden == Hidden.Top) out else 0f)
        val end = Offset(margin + size.width, margin + size.height + if (hidden == Hidden.Bottom) out else 0f)
        val soft = RenderEffect.createBlurEffect(blur.toPx(), blur.toPx(), Shader.TileMode.CLAMP)
        layer.renderEffect = (if (Build.VERSION.SDK_INT >= 33) {
            lens(soft, start, end, radius, minOf(22.dp.toPx(), size.minDimension / 2), 26.dp.toPx(), if (look.isDark) 0.3f else 0.45f)
        } else {
            soft
        }).asComposeRenderEffect()
        val whole = IntSize(ceil(size.width + margin * 2).toInt(), ceil(size.height + margin * 2).toInt())
        onDrawBehind {
            val from = behind.at - at
            layer.record(size = whole) { page(behind, from + Offset(margin, margin), look.bg) }
            translate(-margin, -margin) { drawLayer(layer) }
            drawRect(tint)
        }
    }
    return clip(shape).then(drawn).rim(shape)
}

private fun DrawScope.page(behind: Behind, from: Offset, ground: Color) {
    drawRect(ground, size = Size(size.width, size.height))
    translate(from.x, from.y) { drawLayer(behind.layer) }
}

/** Light on the edges of glass: bright at the top left, weaker at the bottom right */
@Composable
fun Modifier.rim(shape: Shape): Modifier {
    val look = LocalLook.current
    if (!look.isGlass) return border(1.dp, look.line, shape)
    val (near, middle, far) = if (look.isDark) Triple(0.42f, 0.08f, 0.2f) else Triple(0.95f, 0.35f, 0.7f)
    return border(1.dp, Brush.linearGradient(listOf(near, middle, far).map { Color.White.copy(alpha = it) }), shape)
}
