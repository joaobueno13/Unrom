package dev.ersa.extractor

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.ManagedActivityResultLauncher
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenDocumentTree
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle

private val ANY_FILE = arrayOf("*/*")

class MainActivity : ComponentActivity() {
    private val model: ExtractorViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(colors()) {
                val ui by model.ui.collectAsStateWithLifecycle()
                ExtractorScreen(ui, actions())
            }
        }
    }

    @Composable
    private fun actions(): Actions {
        val prod = filePicker(model::importProd)
        val title = filePicker(model::importTitle)
        val rom = filePicker(model::pickRom)
        val update = filePicker(model::pickUpdate)
        val dlcs = rememberLauncherForActivityResult(OpenMultipleDocuments()) { if (it.isNotEmpty()) model.pickDlcs(it) }
        val out = rememberLauncherForActivityResult(OpenDocumentTree()) { if (it != null) model.pickOut(it) }
        // Without the permission there is no notification, but the extraction works the same.
        val notifications = rememberLauncherForActivityResult(RequestPermission()) { model.extract() }
        return Actions(
            hasStorageAccess = Environment::isExternalStorageManager,
            openStorageSettings = ::openStorageSettings,
            pickProd = { prod.launch(ANY_FILE) },
            pickTitle = { title.launch(ANY_FILE) },
            removeTitle = model::removeTitle,
            pickRom = { rom.launch(ANY_FILE) },
            pickUpdate = { update.launch(ANY_FILE) },
            clearUpdate = model::clearUpdate,
            pickDlcs = { dlcs.launch(ANY_FILE) },
            clearDlcs = model::clearDlcs,
            pickOut = { out.launch(null) },
            setMergeDlc = model::setMergeDlc,
            extract = {
                if (Build.VERSION.SDK_INT >= 33) notifications.launch(Manifest.permission.POST_NOTIFICATIONS) else model.extract()
            },
            cancel = Extraction::cancel,
        )
    }

    @Composable
    private fun filePicker(onPick: (Uri) -> Unit): ManagedActivityResultLauncher<Array<String>, Uri?> =
        rememberLauncherForActivityResult(OpenDocument()) { if (it != null) onPick(it) }

    private fun openStorageSettings() {
        try {
            val app = Uri.fromParts("package", packageName, null)
            startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, app))
        } catch (_: ActivityNotFoundException) {
            startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
        }
    }
}

@Composable
private fun colors() = when {
    Build.VERSION.SDK_INT >= 31 && isSystemInDarkTheme() -> dynamicDarkColorScheme(LocalContext.current)
    Build.VERSION.SDK_INT >= 31 -> dynamicLightColorScheme(LocalContext.current)
    isSystemInDarkTheme() -> darkColorScheme()
    else -> lightColorScheme()
}
