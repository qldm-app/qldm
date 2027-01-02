package app.qldm

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * A screen with a header. The content goes on under the header and the tab bar, and must keep
 * its first and last rows clear of them with the given space. `below` is the height of the tab bar.
 */
@Composable
fun Screen(below: PaddingValues, header: @Composable ColumnScope.() -> Unit, button: @Composable () -> Unit = {}, content: @Composable (PaddingValues) -> Unit) {
    val look = LocalLook.current
    val round = RoundedCornerShape(bottomStart = 28.dp, bottomEnd = 28.dp)
    Scaffold(
        topBar = {
            val back = if (look.isGlass) Modifier.glass(round, 28.dp, hidden = Hidden.Top) else Modifier.background(look.bg)
            Column(Modifier.fillMaxWidth().then(back).statusBarsPadding(), content = header)
        },
        bottomBar = { Spacer(Modifier.height(below.calculateBottomPadding())) },
        floatingActionButton = button,
        containerColor = Color.Transparent,
        contentColor = look.ink,
    ) { space -> Page { content(space) } }
}

/** A header that is only a title */
@Composable
fun TitleBar(text: String) {
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) { Title(text) }
}

/** `news` is the reason for the dot at the icon. */
class Tab(val icon: String, val name: String, val news: String? = null)

@Composable
private fun TabIcon(tab: Tab, color: Color = LocalLook.current.ink) = Box {
    Glyph(tab.icon, color = color)
    if (tab.news != null) Box(Modifier.align(Alignment.TopEnd).offset(3.dp, (-2).dp).size(9.dp).background(MaterialTheme.colorScheme.primary, CircleShape).semantics { contentDescription = tab.news })
}

@Composable
fun TabBar(tabs: List<Tab>, chosen: Int, choose: (Int) -> Unit) {
    val look = LocalLook.current
    if (!look.isGlass) {
        NavigationBar {
            tabs.forEachIndexed { index, tab ->
                NavigationBarItem(chosen == index, { choose(index) }, { TabIcon(tab) }, label = { Text(tab.name) })
            }
        }
        return
    }
    val place by animateFloatAsState(chosen.toFloat(), spring(dampingRatio = 0.72f, stiffness = 420f))
    // Covers the content between the tab bar and the navigation buttons.
    val fade = Brush.verticalGradient(0f to look.bg.copy(alpha = 0f), 0.75f to look.bg.copy(alpha = 0.85f), 1f to look.bg.copy(alpha = 0.95f))
    Box(Modifier.fillMaxWidth().background(fade).navigationBarsPadding().padding(horizontal = 18.dp, vertical = 10.dp), Alignment.Center) {
        BoxWithConstraints(Modifier.widthIn(max = 460.dp).fillMaxWidth().height(66.dp).glass(CircleShape, 33.dp).padding(5.dp).selectableGroup()) {
            val width = maxWidth / tabs.size
            Box(Modifier.offset(width * place).width(width).fillMaxHeight().clip(CircleShape).background(MaterialTheme.colorScheme.secondaryContainer).rim(CircleShape))
            Row {
                tabs.forEachIndexed { index, tab ->
                    val isChosen = index == chosen
                    Column(
                        Modifier.width(width).fillMaxHeight().clip(CircleShape).selectable(isChosen, role = Role.Tab) { choose(index) }.padding(horizontal = 8.dp),
                        Arrangement.Center, Alignment.CenterHorizontally,
                    ) {
                        TabIcon(tab, if (isChosen) MaterialTheme.colorScheme.primary else look.ink)
                        Text(
                            tab.name, color = look.ink, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            fontWeight = if (isChosen) FontWeight.SemiBold else FontWeight.Medium,
                        )
                    }
                }
            }
        }
    }
}
