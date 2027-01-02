package app.qldm

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.DayOfWeek
import java.time.format.TextStyle
import java.util.Locale
import org.json.JSONArray
import org.json.JSONObject

private fun time(minute: Int) = String.format(Locale.ROOT, "%02d:%02d", minute / 60 % 24, minute % 60)

/** The rules for the times of the week */
@Composable
fun ScheduleScreen(options: Options, settings: JSONObject, below: PaddingValues, close: () -> Unit) {
    val rules = settings.getJSONArray("schedule").objects()
    fun save(rules: List<JSONObject>) = options.change("schedule" to rules)
    fun add(what: String, value: Long, from: Int, to: Int) =
        save(rules + json("on" to true, "days" to JSONArray(List(7) { true }), "from" to from, "to" to to, "does" to json(what to value)))
    BackHandler(onBack = close)
    Screen(below, { BackBar(t("Schedule"), close) }) { space ->
        Column(Modifier.verticalScroll(rememberScrollState()).padding(space).padding(bottom = 24.dp)) {
            if (rules.isEmpty()) {
                Gap()
                Group(null) { Small(t("No rules yet. For example, download large files only at night, or slow down during working hours."), Modifier.padding(16.dp)) }
            }
            rules.forEachIndexed { index, rule ->
                Gap()
                RuleCard(rule, queuesOf(settings), { save(rules.toMutableList().also { all -> all[index] = it }) }) { save(rules.filterIndexed { at, _ -> at != index }) }
            }
            Column(Modifier.padding(16.dp), Arrangement.spacedBy(10.dp)) {
                QuietButton(t("Run a queue"), Modifier.fillMaxWidth()) { add("run", 0, 23 * 60, 7 * 60) }
                QuietButton(t("Limit the speed"), Modifier.fillMaxWidth()) { add("limit", 1L shl 20, 9 * 60, 17 * 60) }
            }
        }
    }
}

@Composable
private fun RuleCard(rule: JSONObject, queues: List<JSONObject>, change: (JSONObject) -> Unit, remove: () -> Unit) {
    val does = rule.getJSONObject("does")
    val isRun = does.has("run")
    val (from, to) = rule.getInt("from") to rule.getInt("to")
    Group(null) {
        SwitchRow(
            if (isRun) t("Run queue") else t("Limit the speed"),
            if (isRun) t("Outside these times the queue waits.") else t("Replaces the speed limit of the settings during these times."),
            rule.getBoolean("on"),
        ) { change(rule.with("on" to it)) }
        if (isRun) {
            ChoiceRow(t("Queue"), null, queues.map { it.getLong("id") to nameOf(it) }, does.getLong("run")) { change(rule.with("does" to json("run" to it))) }
        } else {
            val limit = does.getLong("limit")
            ChoiceRow(t("Speed limit"), null, limits(limit), limit) { change(rule.with("does" to json("limit" to it))) }
        }
        Days(rule.getJSONArray("days")) { change(rule.with("days" to it)) }
        TimeRow(t("From"), from, null) { change(rule.with("from" to it)) }
        val note = if (from == to) t("The whole day.") else if (to < from) t("Ends on the next day.") else null
        TimeRow(t("To"), to, note) { change(rule.with("to" to it)) }
        OpenRow(t("Remove rule"), null, open = remove)
    }
}

@Composable
private fun Days(days: JSONArray, change: (JSONArray) -> Unit) {
    val look = LocalLook.current
    val locale = Locale.forLanguageTag(Words.language.code)
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp), Arrangement.spacedBy(6.dp)) {
        for (day in DayOfWeek.entries) {
            val index = day.value - 1
            val isOn = days.getBoolean(index)
            val name = day.getDisplayName(TextStyle.FULL_STANDALONE, locale)
            Box(
                Modifier.size(40.dp).clip(CircleShape).background(if (isOn) MaterialTheme.colorScheme.primary else look.up2)
                    .toggleable(isOn, role = Role.Checkbox) { on -> change(JSONArray(List(7) { if (it == index) on else days.getBoolean(it) })) }
                    .semantics { contentDescription = name },
                Alignment.Center,
            ) {
                Text(day.getDisplayName(TextStyle.NARROW_STANDALONE, locale), color = if (isOn) MaterialTheme.colorScheme.onPrimary else look.ink, fontSize = 15.sp)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TimeRow(title: String, minute: Int, about: String?, change: (Int) -> Unit) {
    var isOpen by remember { mutableStateOf(false) }
    OpenRow(title, time(minute), about) { isOpen = true }
    if (!isOpen) return
    val state = rememberTimePickerState(minute / 60 % 24, minute % 60, is24Hour = true)
    FormDialog(title, { isOpen = false }, true, save = { change(state.hour * 60 + state.minute) }) { TimePicker(state, Modifier.align(Alignment.CenterHorizontally)) }
}
