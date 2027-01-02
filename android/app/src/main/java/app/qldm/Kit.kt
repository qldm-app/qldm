package app.qldm

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.DialogProperties
import kotlin.math.roundToInt

@Composable
fun Glyph(name: String, label: String? = null, color: Color = LocalLook.current.ink, size: Int = 24) {
    Icon(icon(name), label, Modifier.size(size.dp), color)
}

@Composable
fun Title(text: String, modifier: Modifier = Modifier, lines: Int = Int.MAX_VALUE) {
    Text(text, modifier.semantics { heading() }, fontSize = 26.sp, fontWeight = FontWeight.SemiBold, maxLines = lines, overflow = TextOverflow.Ellipsis)
}

@Composable
fun Small(text: String, modifier: Modifier = Modifier, color: Color = LocalLook.current.dim, lines: Int = Int.MAX_VALUE) {
    Text(text, modifier, color, fontSize = 13.sp, lineHeight = 18.sp, maxLines = lines)
}

/** A group of rows with a heading */
@Composable
fun Group(title: String?, content: @Composable ColumnScope.() -> Unit) {
    val look = LocalLook.current
    val round = RoundedCornerShape(look.round(18))
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
        if (title != null) {
            Text(
                title, Modifier.padding(start = 4.dp, top = 20.dp, bottom = 8.dp).semantics { heading() },
                look.dim, fontSize = 14.sp, fontWeight = FontWeight.Medium,
            )
        }
        Column(Modifier.fillMaxWidth().clip(round).background(look.up).rim(round), content = content)
    }
}

/** Space above a group without a heading */
@Composable
fun Gap() = Spacer(Modifier.height(14.dp))

@Composable
private fun Line(title: String, about: String?, modifier: Modifier, end: @Composable RowScope.() -> Unit) {
    Row(
        modifier.fillMaxWidth().heightIn(min = 60.dp).padding(horizontal = 16.dp, vertical = 10.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 16.sp)
            if (about != null) Small(about)
        }
        end()
    }
}

@Composable
fun SwitchRow(title: String, about: String?, on: Boolean, change: (Boolean) -> Unit) {
    Line(title, about, Modifier.toggleable(on, role = Role.Switch, onValueChange = change)) { Switch(on, null) }
}

@Composable
fun OpenRow(title: String, value: String?, about: String? = null, open: (() -> Unit)? = null) {
    Line(title, about, if (open == null) Modifier else Modifier.clickable(role = Role.Button, onClick = open)) {
        if (value != null) Text(value, Modifier.widthIn(max = 190.dp), LocalLook.current.run { if (open == null) dim else key }, fontSize = 15.sp, textAlign = TextAlign.End, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

/** A row with its own buttons */
@Composable
fun ActionsRow(title: String, about: String?, buttons: @Composable RowScope.() -> Unit) = Line(title, about, Modifier, buttons)

@Composable
fun RadioRow(title: String, about: String?, isChosen: Boolean, choose: () -> Unit) =
    Line(title, about, Modifier.selectable(isChosen, role = Role.RadioButton, onClick = choose)) { RadioButton(isChosen, null) }

@Composable
fun SliderRow(title: String, about: String?, percent: Int, change: (Int) -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp)) {
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            Text(title, fontSize = 16.sp)
            Text("$percent %", color = LocalLook.current.key, fontSize = 15.sp)
        }
        Slider(percent / 100f, { change((it * 100).roundToInt()) }, Modifier.semantics { contentDescription = title })
        if (about != null) Small(about)
    }
}

/** A row that opens a dialog with the possible values */
@Composable
fun <T> ChoiceRow(title: String, about: String?, all: List<Pair<T, String>>, chosen: T, choose: (T) -> Unit) {
    var isOpen by remember { mutableStateOf(false) }
    OpenRow(title, all.firstOrNull { it.first == chosen }?.second ?: chosen.toString(), about) { isOpen = true }
    if (isOpen) ChoiceDialog(title, all, chosen, { isOpen = false }, choose)
}

@Composable
private fun CancelButton(close: () -> Unit) = TextButton(close) { Text(t("Cancel"), color = LocalLook.current.key) }

@Composable
private fun Question(
    close: () -> Unit, confirmButton: @Composable () -> Unit, dismissButton: (@Composable () -> Unit)? = null,
    title: @Composable () -> Unit, text: @Composable () -> Unit,
) {
    val look = LocalLook.current
    val round = RoundedCornerShape(28.dp)
    val color = if (look.isGlass) Color.Transparent else MaterialTheme.colorScheme.surfaceContainerHigh
    // The keyboard must not cover the buttons of long forms. The window of the dialog learns the size of the system bars
    // too late, and would move after it has opened, so the size comes from the window below. The system keeps the window
    // below the status bar.
    val bar = WindowInsets.systemBars.getBottom(LocalDensity.current)
    val spaces = Modifier.windowInsetsPadding(WindowInsets(bottom = bar).union(WindowInsets.ime))
    AlertDialog(close, confirmButton, spaces.glass(round, 28.dp, look.thick, 18.dp), dismissButton, null, title, text, round, color, properties = DialogProperties(decorFitsSystemWindows = false))
}

@Composable
fun <T> ChoiceDialog(title: String, all: List<Pair<T, String>>, chosen: T, close: () -> Unit, choose: (T) -> Unit) {
    Question(
        close,
        confirmButton = { CancelButton(close) },
        title = { Text(title, fontSize = 20.sp) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                for ((value, name) in all) {
                    val isChosen = value == chosen
                    Row(
                        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
                            .selectable(isChosen, role = Role.RadioButton) {
                                close()
                                choose(value)
                            }
                            .padding(vertical = 12.dp, horizontal = 4.dp),
                        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                    ) {
                        RadioButton(isChosen, null)
                        Text(name, fontSize = 16.sp)
                    }
                }
            }
        },
    )
}

/** Asks for a name. `check` returns what is wrong with it, or null. */
@Composable
fun NameDialog(title: String, label: String, start: String, close: () -> Unit, save: (String) -> Unit) {
    var name by remember { mutableStateOf(start) }
    Question(
        close,
        confirmButton = {
            TextButton({
                close()
                save(name.trim())
            }, enabled = name.isNotBlank()) { Text(t("Save"), color = if (name.isBlank()) LocalLook.current.faint else LocalLook.current.key) }
        },
        dismissButton = { CancelButton(close) },
        title = { Text(title, fontSize = 20.sp) },
        text = { OutlinedTextField(name, { name = it }, label = { Text(label) }, singleLine = true) },
    )
}

@Composable
fun Field(label: String, value: String, example: String? = null, problem: String? = null, isSecret: Boolean = false, isNumber: Boolean = false, change: (String) -> Unit) {
    OutlinedTextField(
        value, change, Modifier.fillMaxWidth(), label = { Text(label) }, placeholder = example?.let { { Text(it) } }, isError = problem != null, singleLine = true,
        supportingText = problem?.let { { Text(it) } }, visualTransformation = if (isSecret) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = when {
            isSecret -> KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password)
            isNumber -> KeyboardOptions(keyboardType = KeyboardType.Number)
            else -> KeyboardOptions.Default
        },
    )
}

/** A dialog with several fields. With `stays`, it remains open after `save`. */
@Composable
fun FormDialog(title: String, close: () -> Unit, canSave: Boolean, remove: (() -> Unit)? = null, save: () -> Unit, label: String = t("Save"), stays: Boolean = false, isMain: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val look = LocalLook.current
    fun button(act: () -> Unit) = {
        // Closing forgets what is edited.
        act()
        close()
    }
    Question(
        close,
        confirmButton = {
            val act = if (stays) save else button(save)
            if (isMain) MainButton(label, Modifier.widthIn(min = 112.dp), canSave, act)
            else TextButton(act, enabled = canSave) { Text(label, color = if (canSave) look.key else look.faint) }
        },
        dismissButton = {
            Row {
                if (remove != null) TextButton(button(remove)) { Text(t("Remove"), color = look.bad) }
                if (stays) TextButton(close) { Text(t("Close"), color = look.key) } else CancelButton(close)
            }
        },
        title = { Text(title, fontSize = 20.sp) },
        text = { Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp), content = content) },
    )
}

/** A dialog that only shows something */
@Composable
fun InfoDialog(title: String, close: () -> Unit, label: String = t("Close"), act: () -> Unit = close, content: @Composable ColumnScope.() -> Unit) {
    Question(
        close,
        confirmButton = { TextButton(act) { Text(label, color = LocalLook.current.key) } },
        title = { Text(title, fontSize = 20.sp) },
        text = { Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp), content = content) },
    )
}

/** A line of a form that opens a menu with the possible values */
@Composable
fun <T> MenuLine(title: String, all: List<Pair<T, String>>, chosen: T, icon: String? = null, choose: (T) -> Unit) {
    var isOpen by remember { mutableStateOf(false) }
    Box {
        OpenLine(title, all.firstOrNull { it.first == chosen }?.second ?: all.firstOrNull()?.second.orEmpty(), icon) { isOpen = true }
        Menu(isOpen, { isOpen = false }) {
            for ((value, name) in all) {
                DropdownMenuItem({ Text(name) }, {
                    isOpen = false
                    choose(value)
                })
            }
        }
    }
}

@Composable
fun Menu(isOpen: Boolean, close: () -> Unit, content: @Composable ColumnScope.() -> Unit) =
    DropdownMenu(isOpen, close, shape = RoundedCornerShape(LocalLook.current.round(12)), containerColor = LocalLook.current.sheet, content = content)

@Composable
fun SureDialog(title: String, about: String, action: String, close: () -> Unit, more: @Composable () -> Unit = {}, act: () -> Unit) {
    Question(
        close,
        confirmButton = {
            TextButton({
                close()
                act()
            }) { Text(action, color = LocalLook.current.bad) }
        },
        dismissButton = { CancelButton(close) },
        title = { Text(title, fontSize = 20.sp) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(about)
                more()
            }
        },
    )
}

/** A short message above the tab bar */
@Composable
fun Note(text: String) {
    val look = LocalLook.current
    val shape = RoundedCornerShape(look.round(14))
    val back = if (look.isGlass) Modifier.glass(shape, look.round(14), look.thick) else Modifier.clip(shape).background(look.up3)
    Text(text, Modifier.fillMaxWidth().padding(16.dp, 8.dp).then(back).padding(18.dp, 14.dp), look.ink, fontSize = 15.sp)
}

@Composable
fun MainButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, act: () -> Unit) {
    Button(act, modifier.defaultMinSize(minHeight = 50.dp), enabled, LocalLook.current.capsule(16), contentPadding = PaddingValues(12.dp, 8.dp)) {
        Text(text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    }
}

@Composable
fun QuietButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, act: () -> Unit) {
    val look = LocalLook.current
    androidx.compose.material3.OutlinedButton(
        act, modifier.defaultMinSize(minHeight = 50.dp), enabled, LocalLook.current.capsule(16),
        border = BorderStroke(1.dp, look.line), contentPadding = PaddingValues(12.dp, 8.dp),
    ) { Text(text, color = look.ink, fontSize = 16.sp, textAlign = TextAlign.Center) }
}

@Composable
fun RoundButton(name: String, label: String, filled: Boolean = false, act: () -> Unit) {
    val look = LocalLook.current
    val color = if (filled) MaterialTheme.colorScheme.primary else look.up2
    IconButton(act) {
        Box(Modifier.size(38.dp).background(color, CircleShape).then(if (look.isGlass) Modifier.rim(CircleShape) else Modifier), Alignment.Center) {
            Glyph(name, label, if (filled) MaterialTheme.colorScheme.onPrimary else look.ink, 20)
        }
    }
}

@Composable
fun Bar(progress: Float?, color: Color, modifier: Modifier = Modifier) {
    val look = LocalLook.current
    Box(modifier.fillMaxWidth().clip(CircleShape).background(look.ink.copy(alpha = 0.1f))) {
        Box(Modifier.fillMaxWidth(progress ?: 0f).fillMaxHeight().background(color, CircleShape))
    }
}

@Composable
fun Check(text: String, on: Boolean, about: String? = null, isStrong: Boolean = false, more: String? = null, change: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().toggleable(on, role = Role.Checkbox, onValueChange = change).heightIn(min = 46.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Checkbox(on, null)
        Column(Modifier.weight(1f)) {
            Text(text, fontSize = 15.sp, fontWeight = if (isStrong) FontWeight.SemiBold else null, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (more != null) Small(more, lines = 1)
        }
        if (about != null) Small(about)
    }
}
