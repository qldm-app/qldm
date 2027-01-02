package app.qldm

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Surface
import androidx.compose.material3.TextButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private val LINE = "=".repeat(80)

/** The license texts of QLDM and its libraries, from tools/licenses.mjs */
@Composable
fun LicensesDialog(app: App, close: () -> Unit) {
    val parts by produceState(emptyList<String>()) {
        value = withContext(Dispatchers.IO) {
            try {
                app.assets.open("licenses.txt").bufferedReader().use { it.readText() }.split("\n\n").filter { it.isNotBlank() }
            } catch (_: IOException) {
                // Only the package script adds the file.
                emptyList()
            }
        }
    }
    Dialog(close, DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.safeDrawingPadding()) {
                Row(Modifier.fillMaxWidth().padding(20.dp, 8.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                    Title(t("Licenses"))
                    TextButton(close) { Text(t("Close")) }
                }
                LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(20.dp, 4.dp, 20.dp, 24.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    items(parts) { part ->
                        // The names of the libraries are between two lines of equal signs.
                        val text = part.trim('\n')
                        if (text.startsWith(LINE)) Text(text.replace(LINE, "").trim(), fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 14.dp)) else Small(text)
                    }
                }
            }
        }
    }
}
